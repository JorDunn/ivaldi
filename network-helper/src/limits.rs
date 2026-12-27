//! How many calls may wait at the same time, so that one program or user cannot block the
//! helper for the others.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

const PER_USER: usize = 4;
const IN_ALL: usize = 16;

#[derive(Default, Clone)]
pub struct Waiting(Arc<Mutex<Places>>);

#[derive(Default)]
struct Places {
    connections: HashSet<String>,
    users: HashMap<u32, usize>,
}

/// One call's place for its connection. It is free again when this goes away.
pub struct ConnectionPlace {
    waiting: Waiting,
    connection: String,
}

/// One call's place, for its connection and its user.
pub struct Place {
    connection: ConnectionPlace,
    user: u32,
}

impl Waiting {
    /// One place for each connection. It comes before the bus is asked for the user, so that
    /// a flood of calls from one connection stops here.
    pub fn enter(&self, connection: &str) -> Option<ConnectionPlace> {
        let new = self.places().connections.insert(connection.to_owned());
        new.then(|| ConnectionPlace {
            waiting: self.clone(),
            connection: connection.to_owned(),
        })
    }

    fn places(&self) -> MutexGuard<'_, Places> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ConnectionPlace {
    /// Four places for each user, and 16 in all.
    pub fn for_user(self, user: u32) -> Option<Place> {
        {
            let mut places = self.waiting.places();
            let all: usize = places.users.values().sum();
            let own = places.users.get(&user).copied().unwrap_or_default();
            if own >= PER_USER || all >= IN_ALL {
                return None;
            }
            places.users.insert(user, own + 1);
        }
        Some(Place {
            connection: self,
            user,
        })
    }
}

impl Drop for ConnectionPlace {
    fn drop(&mut self) {
        self.waiting.places().connections.remove(&self.connection);
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut places = self.connection.waiting.places();
        if let Some(count) = places.users.get_mut(&self.user) {
            *count -= 1;
            if *count == 0 {
                places.users.remove(&self.user);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(waiting: &Waiting, connection: &str, user: u32) -> Option<Place> {
        waiting.enter(connection)?.for_user(user)
    }

    #[test]
    fn a_connection_has_one_place() {
        let waiting = Waiting::default();
        let first = enter(&waiting, ":1.1", 1000).unwrap();
        assert!(enter(&waiting, ":1.1", 1000).is_none());
        assert!(enter(&waiting, ":1.2", 1000).is_some());
        drop(first);
        assert!(enter(&waiting, ":1.1", 1000).is_some());
    }

    #[test]
    fn a_user_has_four_places_and_leaves_the_others_theirs() {
        let waiting = Waiting::default();
        let mut places: Vec<_> = (0..4)
            .map(|n| enter(&waiting, &format!(":1.{n}"), 1000).unwrap())
            .collect();
        assert!(enter(&waiting, ":1.9", 1000).is_none());
        assert!(enter(&waiting, ":1.9", 1001).is_some());
        places.pop();
        assert!(enter(&waiting, ":1.9", 1000).is_some());
    }

    #[test]
    fn there_are_16_places_in_all() {
        let waiting = Waiting::default();
        let mut places: Vec<_> = (0..16)
            .map(|n| enter(&waiting, &format!(":1.{n}"), n / 4).unwrap())
            .collect();
        assert!(enter(&waiting, ":1.99", 99).is_none());
        places.clear();
        assert!(enter(&waiting, ":1.99", 99).is_some());
        assert!(waiting.places().users.is_empty());
        assert!(waiting.places().connections.is_empty());
    }
}
