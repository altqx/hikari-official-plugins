use crate::model::{self, Chain};
use serde::Serialize;
use serde_json::Value;

pub const FILE: &str = "chains.json";
pub const UNREADABLE_FILE: &str = "chains.unreadable.json";

pub trait DataFiles {
    fn read(&mut self, path: &str) -> Option<String>;
    fn write(&mut self, path: &str, text: &str) -> Result<(), String>;
}

#[derive(Clone, Debug, Default)]
pub struct Store {
    pub chains: Vec<Chain>,
    pub problem: Option<String>,
}

#[derive(Serialize)]
struct SavedStore<'a> {
    format: u32,
    chains: &'a [Chain],
}

impl Store {
    pub fn open<F: DataFiles + ?Sized>(files: &mut F) -> Self {
        let mut store = Self::default();
        let Some(text) = files.read(FILE) else {
            return store;
        };
        let parsed: Result<Value, _> = serde_json::from_str(&text);
        let data = match parsed {
            Ok(v) => v,
            Err(err) => {
                let _ = files.write(UNREADABLE_FILE, &text);
                store.problem = Some(err.to_string());
                return store;
            }
        };
        let Some(raw_chains) = data.get("chains").and_then(Value::as_array) else {
            let _ = files.write(UNREADABLE_FILE, &text);
            store.problem = Some("no chains".to_owned());
            return store;
        };
        for item in raw_chains {
            if let Ok(chain) = model::parse_validated_chain(item) {
                store.chains.push(chain);
            }
        }
        store
    }

    pub fn save<F: DataFiles + ?Sized>(&self, files: &mut F) -> Result<(), String> {
        let payload = SavedStore {
            format: model::FORMAT,
            chains: &self.chains,
        };
        let encoded = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
        files.write(FILE, &encoded)
    }

    pub fn find(&self, name: &str) -> Option<(usize, &Chain)> {
        self.chains.iter().enumerate().find(|(_, c)| c.name == name)
    }

    pub fn find_mut(&mut self, name: &str) -> Option<(usize, &mut Chain)> {
        self.chains
            .iter_mut()
            .enumerate()
            .find(|(_, c)| c.name == name)
    }

    pub fn unique(&self, name: &str, except_index: Option<usize>) -> String {
        let taken = |candidate: &str| {
            self.chains
                .iter()
                .enumerate()
                .any(|(i, c)| Some(i) != except_index && c.name == candidate)
        };
        if !taken(name) {
            return name.to_owned();
        }
        let mut n = 2usize;
        loop {
            let candidate = format!("{name} ({n})");
            if !taken(&candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    pub fn add(&mut self, mut chain: Chain) -> &mut Chain {
        chain.name = self.unique(&chain.name, None);
        self.chains.push(chain);
        self.chains.last_mut().expect("just pushed chain")
    }

    pub fn remove(&mut self, name: &str) -> bool {
        if let Some((idx, _)) = self.find(name) {
            self.chains.remove(idx);
            true
        } else {
            false
        }
    }

    pub fn rename(&mut self, old: &str, new: &str) -> bool {
        if new.is_empty() {
            return false;
        }
        let Some((idx, _)) = self.find(old) else {
            return false;
        };
        if new != old {
            let unique_name = self.unique(new, Some(idx));
            self.chains[idx].name = unique_name;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Step, command_step, new_chain};
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct MemFiles {
        data: BTreeMap<String, String>,
    }

    impl MemFiles {
        fn with(entries: &[(&str, &str)]) -> Self {
            let mut data = BTreeMap::new();
            for (k, v) in entries {
                data.insert((*k).to_owned(), (*v).to_owned());
            }
            Self { data }
        }
    }

    impl DataFiles for MemFiles {
        fn read(&mut self, path: &str) -> Option<String> {
            self.data.get(path).cloned()
        }

        fn write(&mut self, path: &str, text: &str) -> Result<(), String> {
            self.data.insert(path.to_owned(), text.to_owned());
            Ok(())
        }
    }

    #[test]
    fn chains_survive_save_and_fresh_open() {
        let mut files = MemFiles::default();
        let mut s = Store::open(&mut files);
        let mut chain = new_chain("Signs");
        chain
            .steps
            .push(command_step("EDIT_LINE_DUPLICATE", Some("Duplicate")));
        s.add(chain);
        s.add(new_chain("Empty"));
        s.save(&mut files).unwrap();

        let again = Store::open(&mut files);
        assert_eq!(again.chains.len(), 2);
        let (_, signs) = again.find("Signs").unwrap();
        let Step::Command(ref cmd) = signs.steps[0] else {
            panic!("expected command step");
        };
        assert_eq!(cmd.command, "EDIT_LINE_DUPLICATE");
        assert!(files.data[FILE].contains("\"steps\":[]"));
    }

    #[test]
    fn names_stay_unique_when_adding_and_renaming() {
        let mut files = MemFiles::default();
        let mut s = Store::open(&mut files);
        s.add(new_chain("Signs"));
        assert_eq!(s.add(new_chain("Signs")).name, "Signs (2)");
        assert_eq!(s.add(new_chain("Signs")).name, "Signs (3)");
        assert!(s.rename("Signs (3)", "Signs"));
        assert_eq!(s.chains[2].name, "Signs (3)");
        assert!(!s.rename("Nope", "x"));
        assert!(s.remove("Signs (2)"));
        assert_eq!(s.chains.len(), 2);
    }

    #[test]
    fn unreadable_file_is_kept_aside_and_plugin_starts_empty() {
        let mut files = MemFiles::with(&[(FILE, "{broken")]);
        let s = Store::open(&mut files);
        assert!(s.chains.is_empty());
        assert!(s.problem.is_some());
        assert_eq!(
            files.data.get(UNREADABLE_FILE).map(String::as_str),
            Some("{broken")
        );
    }

    #[test]
    fn invalid_stored_chain_is_dropped_others_load() {
        let mut files = MemFiles::with(&[(
            FILE,
            r#"{"format":1,"chains":[{"name":"ok","steps":[]},{"name":"","steps":[]}]}"#,
        )]);
        let s = Store::open(&mut files);
        assert_eq!(s.chains.len(), 1);
        assert_eq!(s.chains[0].name, "ok");
    }
}
