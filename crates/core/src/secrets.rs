//! Credential storage. Secrets live only in the operating system's credential manager (macOS
//! Keychain, Windows Credential Manager, Linux Secret Service), never in files, SQLite or logs.

use crate::error::Result;
use std::{collections::HashMap, sync::Mutex};
use zeroize::Zeroizing;

pub type Secret = Zeroizing<String>;

/// Calls may block on the operating system, so async code goes through `spawn_blocking`.
pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<Secret>>;
    fn set(&self, key: &str, value: &str) -> Result<()>;
    fn delete(&self, key: &str) -> Result<()>;
}

/// `scope` is the id of the folder, request or environment, `workspace` for the workspace itself.
pub fn variable_key(workspace: &str, scope: &str, name: &str) -> String {
    format!("{workspace}/var/{scope}/{name}")
}
pub fn auth_key(workspace: &str, node: &str, field: &str) -> String {
    format!("{workspace}/auth/{node}/{field}")
}
pub fn token_key(workspace: &str, node: &str, environment: &str) -> String {
    format!("{workspace}/oauth/{node}/{environment}")
}
pub const GLOBAL: &str = "global";

/// In-memory store for tests, and for the command line when no credential manager is used.
#[derive(Default)]
pub struct MemoryStore(Mutex<HashMap<String, Secret>>);

impl SecretStore for MemoryStore {
    fn get(&self, key: &str) -> Result<Option<Secret>> {
        Ok(self.0.lock().unwrap_or_else(|p| p.into_inner()).get(key).cloned())
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).insert(key.into(), Zeroizing::new(value.into()));
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).remove(key);
        Ok(())
    }
}

/// Splits values over several entries. Windows limits one credential to 2560 bytes of UTF-16, which
/// many access tokens and private keys exceed.
pub struct Chunked<S>(pub S);
const CHUNK: usize = 1200;
const HEAD: &str = "bakuapi-chunks:";

impl<S: SecretStore> Chunked<S> {
    fn parts(&self, key: &str) -> Result<usize> {
        Ok(self.0.get(key)?.and_then(|v| v.strip_prefix(HEAD).and_then(|n| n.parse().ok())).unwrap_or(0))
    }
}
impl<S: SecretStore> SecretStore for Chunked<S> {
    fn get(&self, key: &str) -> Result<Option<Secret>> {
        let Some(first) = self.0.get(key)? else { return Ok(None) };
        let Some(count) = first.strip_prefix(HEAD).and_then(|n| n.parse::<usize>().ok()) else { return Ok(Some(first)) };
        let mut out = Zeroizing::new(String::with_capacity(count * CHUNK));
        for i in 0..count {
            match self.0.get(&format!("{key}#{i}"))? {
                Some(p) => out.push_str(&p),
                // A half-written value is worse than none.
                None => return Ok(None),
            }
        }
        Ok(Some(out))
    }
    fn set(&self, key: &str, value: &str) -> Result<()> {
        let before = self.parts(key)?;
        let mut count = 0;
        if value.encode_utf16().count() > CHUNK || value.starts_with(HEAD) {
            let mut part = Zeroizing::new(String::new());
            let mut units = 0;
            for c in value.chars() {
                if units + c.len_utf16() > CHUNK {
                    self.0.set(&format!("{key}#{count}"), &part)?;
                    count += 1;
                    part = Zeroizing::new(String::new());
                    units = 0;
                }
                part.push(c);
                units += c.len_utf16();
            }
            self.0.set(&format!("{key}#{count}"), &part)?;
            count += 1;
            self.0.set(key, &format!("{HEAD}{count}"))?;
        } else {
            self.0.set(key, value)?;
        }
        for i in count..before {
            self.0.delete(&format!("{key}#{i}"))?;
        }
        Ok(())
    }
    fn delete(&self, key: &str) -> Result<()> {
        for i in 0..self.parts(key)? {
            self.0.delete(&format!("{key}#{i}"))?;
        }
        self.0.delete(key)
    }
}

#[cfg(feature = "keychain")]
pub mod keychain {
    use super::*;
    use crate::error::{Error, ErrorKind};

    pub struct Keychain {
        service: String,
    }
    impl Keychain {
        pub fn open() -> Chunked<Self> {
            Self::named("app.techwithbaku.bakuapi")
        }
        pub fn named(service: &str) -> Chunked<Self> {
            Chunked(Self { service: service.into() })
        }
        fn entry(&self, key: &str) -> Result<keyring::Entry> {
            keyring::Entry::new(&self.service, key).map_err(err)
        }
    }
    fn err(e: impl std::fmt::Display) -> Error {
        Error::new(ErrorKind::Credentials, format!("The system credential store is unavailable: {e}"))
            .hint("On Linux, a Secret Service such as GNOME Keyring, KWallet or KeePassXC must be running.")
    }
    impl SecretStore for Keychain {
        fn get(&self, key: &str) -> Result<Option<Secret>> {
            match self.entry(key)?.get_password() {
                Ok(p) => Ok(Some(Zeroizing::new(p))),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(err(e)),
            }
        }
        fn set(&self, key: &str, value: &str) -> Result<()> {
            self.entry(key)?.set_password(value).map_err(err)
        }
        fn delete(&self, key: &str) -> Result<()> {
            match self.entry(key)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(err(e)),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        /// Writes one throwaway entry to the real credential store and removes it again.
        #[test]
        #[ignore = "uses the credential store of this computer"]
        fn round_trip() {
            let s = Keychain::named("app.techwithbaku.bakuapi.selftest");
            let long = "é".repeat(5000);
            s.set("t/key", &long).unwrap();
            assert_eq!(s.get("t/key").unwrap().unwrap().as_str(), long);
            s.delete("t/key").unwrap();
            assert!(s.get("t/key").unwrap().is_none());
            assert!(s.0.get("t/key#0").unwrap().is_none());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_values_are_split_and_cleaned_up() {
        let s = Chunked(MemoryStore::default());
        let long = "a😀".repeat(3000);
        s.set("k", &long).unwrap();
        assert_eq!(s.get("k").unwrap().unwrap().as_str(), long);
        assert!(s.0.0.lock().unwrap().values().all(|v| v.encode_utf16().count() <= CHUNK));
        s.set("k", "short").unwrap();
        assert_eq!(s.get("k").unwrap().unwrap().as_str(), "short");
        assert_eq!(s.0.0.lock().unwrap().len(), 1);
        s.set("k", "bakuapi-chunks:9").unwrap();
        assert_eq!(s.get("k").unwrap().unwrap().as_str(), "bakuapi-chunks:9");
        s.delete("k").unwrap();
        assert!(s.0.0.lock().unwrap().is_empty());
    }
}
