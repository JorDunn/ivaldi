//! The desktop's file picker, through the portal `org.freedesktop.portal.FileChooser`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

use iced::futures::StreamExt;
use zbus::proxy::{Builder, CacheProperties};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, Proxy};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

/// What the user is asked for.
#[derive(Debug, Clone)]
pub enum Want {
    /// A file with one of these extensions, or any file when there are none.
    File(Vec<String>),
    Folder,
}

/// Opens the picker and waits for the user. Gives the path, or `None` when the user closes
/// the picker.
///
/// # Errors
///
/// Says why there is no picker, or why its answer cannot be used.
pub async fn pick(title: String, want: Want) -> Result<Option<String>, String> {
    // No test may open a window on the desktop of the user who runs it.
    if cfg!(test) {
        return Err(format!("The tests have no file picker for {want:?}"));
    }
    let picked = match Connection::session().await {
        Ok(bus) => ask(&bus, &title, &want).await,
        Err(error) => Err(error),
    };
    picked
        .map_err(|error| format!("The file picker cannot be opened: {error}"))?
        .map(|uri| path(&uri).ok_or_else(|| "The path of the choice cannot be saved".to_owned()))
        .transpose()
}

/// Asks the portal on `bus`. Gives the URI of the choice.
async fn ask(bus: &Connection, title: &str, want: &Want) -> zbus::Result<Option<String>> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let token = format!("ivaldi_{}_{count}", std::process::id());
    let sender = bus
        .unique_name()
        .map(|name| name.as_str())
        .unwrap_or_default();
    let sender = sender.trim_start_matches(':').replace('.', "_");
    // The portal answers from this object, which has to be followed before the question.
    let request = format!("{PORTAL_PATH}/request/{sender}/{token}");
    let request = proxy(bus, &request, "org.freedesktop.portal.Request").await?;
    let mut answers = request.receive_signal("Response").await?;

    let mut options = HashMap::from([("handle_token", Value::from(token.as_str()))]);
    match want {
        Want::Folder => {
            options.insert("directory", true.into());
        }
        Want::File(extensions) if !extensions.is_empty() => {
            // A pattern is for one case, and cameras write `.JPG`.
            let upper = extensions.iter().map(|end| end.to_uppercase());
            let patterns: Vec<_> = extensions
                .iter()
                .cloned()
                .chain(upper)
                .map(|end| (0_u32, format!("*.{end}")))
                .collect();
            let name = extensions.join(", ").to_uppercase();
            options.insert("filters", Value::from(vec![(name, patterns)]));
        }
        Want::File(_) => {}
    }
    let chooser = proxy(bus, PORTAL_PATH, "org.freedesktop.portal.FileChooser").await?;
    // No parent window: iced does not export its own.
    let question = ("", title, options);
    let _: OwnedObjectPath = chooser.call("OpenFile", &question).await?;

    let Some(answer) = answers.next().await else {
        return Err(zbus::Error::Failure("the picker went away".to_owned()));
    };
    let body = answer.body();
    let (code, mut results): (u32, HashMap<String, OwnedValue>) = body.deserialize()?;
    match code {
        0 => {
            let uris = results.remove("uris").map(Vec::<String>::try_from);
            Ok(uris.transpose()?.and_then(|uris| uris.into_iter().next()))
        }
        // The user closed it.
        1 => Ok(None),
        _ => Err(zbus::Error::Failure("the picker failed".to_owned())),
    }
}

async fn proxy<'a>(bus: &Connection, path: &str, interface: &'a str) -> zbus::Result<Proxy<'a>> {
    Builder::new(bus)
        .destination(PORTAL)?
        .path(path.to_owned())?
        .interface(interface)?
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

/// The path in a `file://` URI. `None` for another URI, and for a path that is not UTF-8,
/// because `config.toml` cannot hold it.
fn path(uri: &str) -> Option<String> {
    let mut rest = uri.strip_prefix("file://")?.bytes();
    let mut path = Vec::new();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            path.push(byte);
            continue;
        }
        let mut digit = || char::from(rest.next()?).to_digit(16);
        let value = digit()? * 16 + digit()?;
        path.push(u8::try_from(value).ok()?);
    }
    String::from_utf8(path).ok()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use zbus::message::Header;
    use zbus::object_server::SignalEmitter;

    use super::*;

    /// Far longer than an answer takes.
    const LIMIT: Duration = Duration::from_secs(20);

    /// A bus of the test's own, which ends with it. The user's bus is never used.
    struct Bus {
        daemon: Child,
        address: String,
        _temp: tempfile::TempDir,
    }

    impl Bus {
        fn start() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let config = temp.path().join("bus.conf");
            let rules = format!(
                "<busconfig><type>session</type><listen>unix:dir={}</listen>\
                 <auth>EXTERNAL</auth><policy context=\"default\"><allow send_destination=\"*\"/>\
                 <allow own=\"*\"/><allow eavesdrop=\"false\"/></policy></busconfig>",
                temp.path().display()
            );
            fs::write(&config, rules).unwrap();
            let mut daemon = Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--print-address=1"])
                .stdout(Stdio::piped())
                .spawn()
                .expect("this test needs `dbus-daemon`");
            let mut address = String::new();
            let mut out = BufReader::new(daemon.stdout.take().unwrap());
            out.read_line(&mut address).unwrap();
            Self {
                daemon,
                address: address.trim().to_owned(),
                _temp: temp,
            }
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    /// The title, and the options as text.
    type Asked = Arc<Mutex<Vec<(String, String)>>>;

    /// A portal that answers each question at once.
    struct Portal {
        code: u32,
        uri: &'static str,
        asked: Asked,
    }

    #[zbus::interface(name = "org.freedesktop.portal.FileChooser")]
    impl Portal {
        async fn open_file(
            &self,
            _parent: &str,
            title: &str,
            options: HashMap<String, OwnedValue>,
            #[zbus(header)] header: Header<'_>,
            #[zbus(connection)] bus: &Connection,
        ) -> OwnedObjectPath {
            let asker = header.sender().unwrap();
            let token = String::try_from(options["handle_token"].clone()).unwrap();
            let name = asker.trim_start_matches(':').replace('.', "_");
            let path = format!("{PORTAL_PATH}/request/{name}/{token}");
            let mut rest: Vec<_> = options.into_iter().collect();
            rest.retain(|(key, _)| key != "handle_token");
            self.asked
                .lock()
                .unwrap()
                .push((title.to_owned(), format!("{rest:?}")));
            let results = HashMap::from([("uris", Value::from(vec![self.uri]))]);
            let emitter = SignalEmitter::new(bus, path.clone()).unwrap();
            let emitter = emitter.set_destination(asker.to_owned().into());
            emitter
                .emit(
                    "org.freedesktop.portal.Request",
                    "Response",
                    &(self.code, results),
                )
                .await
                .unwrap();
            OwnedObjectPath::try_from(path).unwrap()
        }
    }

    fn picked(code: u32, uri: &'static str, want: Want) -> (zbus::Result<Option<String>>, Asked) {
        let asked = Asked::default();
        let bus = Bus::start();
        let runtime = <iced::executor::Default as iced::Executor>::new().unwrap();
        let (done, wait) = std::sync::mpsc::channel();
        let (address, log) = (bus.address.clone(), asked.clone());
        iced::Executor::spawn(&runtime, async move {
            let connect = || zbus::connection::Builder::address(address.as_str()).unwrap();
            let portal = Portal {
                code,
                uri,
                asked: log,
            };
            let _portal = connect()
                .serve_at(PORTAL_PATH, portal)
                .unwrap()
                .name(PORTAL)
                .unwrap()
                .build()
                .await
                .unwrap();
            let app = connect().build().await.unwrap();
            let _ = done.send(ask(&app, "Wallpaper", &want).await);
        });
        let answer = wait.recv_timeout(LIMIT).expect("the portal answers");
        (answer, asked)
    }

    #[test]
    fn the_portal_is_asked_for_the_files_that_fit_and_its_answer_is_the_choice() {
        let want = Want::File(vec!["png".into(), "jpg".into()]);
        let (answer, asked) = picked(0, "file:///a%20b.png", want);
        assert_eq!(answer.unwrap().as_deref(), Some("file:///a%20b.png"));
        let asked = asked.lock().unwrap();
        let [(title, options)] = &asked[..] else {
            panic!("{asked:?}");
        };
        assert_eq!(title, "Wallpaper");
        for part in ["filters", "*.png", "*.JPG"] {
            assert!(options.contains(part), "{part}: {options}");
        }
        assert!(!options.contains("directory"), "{options}");
    }

    #[test]
    fn a_folder_is_asked_for_and_closing_the_picker_chooses_nothing() {
        let (answer, asked) = picked(1, "file:///a", Want::Folder);
        assert_eq!(answer.unwrap(), None);
        assert!(asked.lock().unwrap()[0].1.contains("directory"));
        assert!(picked(2, "file:///a", Want::Folder).0.is_err());
    }

    #[test]
    fn without_a_portal_the_answer_is_an_error() {
        let bus = Bus::start();
        let address = bus.address.clone();
        let runtime = <iced::executor::Default as iced::Executor>::new().unwrap();
        let (done, wait) = std::sync::mpsc::channel();
        iced::Executor::spawn(&runtime, async move {
            let app = zbus::connection::Builder::address(address.as_str()).unwrap();
            let app = app.build().await.unwrap();
            let _ = done.send(ask(&app, "Wallpaper", &Want::Folder).await);
        });
        let answer = wait.recv_timeout(LIMIT).expect("the bus answers");
        assert!(answer.is_err());
    }

    #[test]
    fn a_file_uri_becomes_a_path() {
        assert_eq!(
            path("file:///a%20b/%C3%A9.png").as_deref(),
            Some("/a b/é.png")
        );
        for bad in ["https://a/b", "file:///%FF", "file:///%2", "file:///%zz"] {
            assert_eq!(path(bad), None, "{bad}");
        }
    }
}
