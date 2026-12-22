use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use hikari_plugin_api::{
    HikariPlugin, InitContext, Value, call, events, files, i18n, json, notify_warning, settings,
    timers,
};

use crate::vale::{self, Alert, Failure};

const DEBOUNCE_MS: u32 = 750;
const PAGE: usize = 5_000;
const MOST: usize = 20_000;
const STDIN_CHUNK: usize = 2 * 1024 * 1024;
const RUN_TIMEOUT_MS: u64 = 120_000;
const CACHE_MOST: usize = 100_000;

const BUNDLED: &[(&str, &str)] = &[
    ("bundled/vale.ini", include_str!("styles/vale.ini")),
    (
        "bundled/styles/HikariSub/Punctuation.yml",
        include_str!("styles/styles/HikariSub/Punctuation.yml"),
    ),
    (
        "bundled/styles/HikariSub/Spacing.yml",
        include_str!("styles/styles/HikariSub/Spacing.yml"),
    ),
    (
        "bundled/styles/HikariSub/Wordiness.yml",
        include_str!("styles/styles/HikariSub/Wordiness.yml"),
    ),
];

struct Settings {
    config: String,
    level: &'static str,
    fields: &'static [&'static str],
}

#[derive(Clone)]
struct Config {
    arg: String,
    files: Vec<String>,
}

struct Target<'a> {
    line: u64,
    field: &'static str,
    text: &'a str,
    blanked: String,
}

#[derive(Default)]
struct Plugin {
    config: Option<Config>,
    cache: HashMap<String, Vec<Alert>>,
    checked: HashMap<u64, u64>,
    dirty: HashSet<u64>,
    timer: Option<u64>,
    last_error: Option<String>,
}

fn t(key: &str, args: &[&str]) -> String {
    let owned: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    i18n::t(key, &owned)
}

fn setting(id: &str) -> Option<Value> {
    settings::get(id).and_then(|raw| serde_json::from_str(&raw).ok())
}

fn read_settings() -> Settings {
    let text = |id: &str| setting(id).and_then(|v| v.as_str().map(str::to_owned));
    let level = match text("min-alert-level").as_deref() {
        Some("warning") => "warning",
        Some("error") => "error",
        _ => "suggestion",
    };
    let fields: &'static [&'static str] = match text("fields").as_deref() {
        Some("text") => &["text"],
        Some("translation") => &["translation"],
        _ => &["text", "translation"],
    };
    Settings {
        config: text("config").unwrap_or_default().trim().to_owned(),
        level,
        fields,
    }
}

fn open(place: &str, path: &str) -> Result<String, String> {
    let raw = files::call(
        "files.open",
        &json!({ "place": place, "path": path }).to_string(),
    )?;
    let opened: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    opened
        .get("file")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("no file handle for {path}"))
}

fn read(place: &str, path: &str, encoding: &str) -> Result<String, String> {
    let file = open(place, path)?;
    let read =
        call("files.read", json!({ "file": file, "encoding": encoding })).map_err(|e| e.message)?;
    read.get("data")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("nothing read from {path}"))
}

fn write_data(path: &str, data: &str, encoding: &str) -> Result<(), String> {
    let file = open("data", path)?;
    call(
        "files.write",
        json!({ "file": file, "data": data, "encoding": encoding }),
    )
    .map(|_| ())
    .map_err(|e| e.message)
}

fn folder_holding(path: &str, content: &str) -> Option<String> {
    let listed = call("files.list", json!({})).ok()?;
    let folders = listed.get("folders")?.as_array()?;
    folders
        .iter()
        .filter_map(|f| f.get("folder")?.as_str())
        .find(|&folder| {
            call(
                "files.read",
                json!({ "folder": folder, "path": path, "encoding": "utf8" }),
            )
            .is_ok_and(|read| read.get("data").and_then(Value::as_str) == Some(content))
        })
        .map(str::to_owned)
}

fn prepare_config(config: &str) -> Result<Config, String> {
    if config.is_empty() {
        for (path, text) in BUNDLED {
            write_data(path, text, "utf8")?;
        }
        return Ok(Config {
            arg: "--config=${data}/bundled/vale.ini".to_owned(),
            files: Vec::new(),
        });
    }
    let path = vale::clean_path(config).ok_or_else(|| t("config-path", &[config]))?;
    let ini = read("vale", &path, "utf8")?;
    vale::styles_path(&ini, &path).map_err(|_| t("styles-outside", &[config]))?;
    let folder = folder_holding(&path, &ini).ok_or_else(|| t("no-folder", &[config]))?;
    Ok(Config {
        arg: format!("--config=${{file:0}}/{path}"),
        files: vec![folder],
    })
}

fn read_lines(document: u64) -> Option<(Vec<Value>, u64)> {
    let mut lines = Vec::new();
    let mut revision = None;
    loop {
        let page = call(
            "lines.list",
            json!({
                "document": document,
                "offset": lines.len(),
                "limit": PAGE,
                "fields": ["text", "translation", "comment", "effect", "generatedFrom"]
            }),
        )
        .ok()?;
        let page_rev = page.get("revision").and_then(Value::as_u64)?;
        if revision.is_some_and(|r| r != page_rev) {
            return None;
        }
        revision = Some(page_rev);
        let batch = page.get("lines").and_then(Value::as_array)?;
        let full = batch.len() == PAGE;
        lines.extend(batch.iter().cloned());
        if !full {
            return Some((lines, page_rev));
        }
    }
}

fn failure_text(failure: &Failure) -> String {
    match &failure.place {
        Some((file, line)) => t("stopped-at", &[file, &line.to_string(), &failure.why]),
        None => t("failed", &[&failure.why]),
    }
}

fn run_vale(texts: &[String], config: &Config, level: &str) -> Result<Vec<Vec<Alert>>, Failure> {
    let out = call(
        "programs.run",
        json!({
            "program": "vale",
            "args": [
                "--output=JSON",
                "--ext=.txt",
                format!("--minAlertLevel={level}"),
                config.arg
            ],
            "files": config.files,
            "stdin": texts.join(vale::SEPARATOR),
            "timeout": RUN_TIMEOUT_MS
        }),
    )
    .map_err(|e| Failure::from(e.message))?;
    let text = |key: &str| out.get(key).and_then(Value::as_str).unwrap_or("");
    let exit = out.get("exitCode").and_then(Value::as_i64).unwrap_or(-1);
    vale::read_run(exit, text("stdout"), text("stderr"), texts)
}

impl Plugin {
    fn init(&mut self) -> Result<Vec<String>, String> {
        events::subscribe("document.changed")?;
        events::subscribe("documents.changed")?;
        events::subscribe("plugin_settings.changed")?;
        self.check_all(false);
        Ok(vec!["check".to_owned()])
    }

    fn on_event(&mut self, name: &str, data: &Value) {
        match name {
            "document.changed" => {
                if let Some(doc) = data.get("document").and_then(Value::as_u64) {
                    self.dirty.insert(doc);
                    self.schedule();
                }
            }
            "documents.changed" => {
                let open: HashSet<u64> = data
                    .get("documents")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_u64)
                    .collect();
                self.checked.retain(|id, _| open.contains(id));
                self.dirty.retain(|id| open.contains(id));
                let new: Vec<u64> = open
                    .into_iter()
                    .filter(|id| !self.checked.contains_key(id))
                    .collect();
                if !new.is_empty() {
                    self.dirty.extend(new);
                    self.schedule();
                }
            }
            "plugin_settings.changed" => self.check_all(false),
            _ => {}
        }
    }

    fn on_timer(&mut self, id: u64) {
        if self.timer != Some(id) {
            return;
        }
        self.timer = None;
        self.flush();
    }

    fn schedule(&mut self) {
        if let Some(old) = self.timer.take() {
            timers::cancel(old);
        }
        match timers::after(DEBOUNCE_MS) {
            Ok(id) => self.timer = Some(id),
            Err(_) => self.flush(),
        }
    }

    fn flush(&mut self) {
        for doc in std::mem::take(&mut self.dirty) {
            if self.check_document(doc, false).is_err() {
                return;
            }
        }
    }

    fn check_all(&mut self, asked: bool) {
        self.config = None;
        self.cache.clear();
        self.checked.clear();
        self.dirty.clear();
        let Ok(listed) = call("documents.list", json!({})) else {
            return;
        };
        let docs: Vec<u64> = listed
            .get("documents")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|d| d.get("document").and_then(Value::as_u64))
            .collect();
        for doc in docs {
            if self.check_document(doc, asked).is_err() {
                return;
            }
        }
    }

    fn report(&mut self, failure: &Failure, asked: bool) -> Result<(), ()> {
        let text = failure_text(failure);
        if asked || self.last_error.as_ref() != Some(&text) {
            notify_warning(asked, &text);
        }
        self.last_error = Some(text);
        Err(())
    }

    fn check_document(&mut self, document: u64, asked: bool) -> Result<(), ()> {
        let settings = read_settings();
        let config = match &self.config {
            Some(config) => config.clone(),
            None => match prepare_config(&settings.config) {
                Ok(config) => self.config.insert(config).clone(),
                Err(why) => return self.report(&why.into(), asked),
            },
        };
        let Some((lines, revision)) = read_lines(document) else {
            return Ok(());
        };
        if !asked && self.checked.get(&document) == Some(&revision) {
            return Ok(());
        }
        let targets: Vec<Target> = lines
            .iter()
            .filter(|line| vale::is_checked(line))
            .flat_map(|line| {
                let id = line.get("id").and_then(Value::as_u64);
                settings.fields.iter().filter_map(move |&field| {
                    let text = line.get(field)?.as_str()?;
                    let blanked = vale::blank_tags(text);
                    (!blanked.trim().is_empty()).then_some(Target {
                        line: id?,
                        field,
                        text,
                        blanked,
                    })
                })
            })
            .collect();

        let mut missing: Vec<String> = targets
            .iter()
            .filter(|t| !self.cache.contains_key(&t.blanked))
            .map(|t| t.blanked.clone())
            .collect();
        missing.sort_unstable();
        missing.dedup();
        if self.cache.len() + missing.len() > CACHE_MOST {
            self.cache.clear();
            missing = targets.iter().map(|t| t.blanked.clone()).collect();
            missing.sort_unstable();
            missing.dedup();
        }
        for chunk in vale::chunks(&missing, STDIN_CHUNK) {
            match run_vale(chunk, &config, settings.level) {
                Ok(found) => self.cache.extend(chunk.iter().cloned().zip(found)),
                Err(failure) => return self.report(&failure, asked),
            }
        }

        let problems: Vec<vale::Problem> = targets
            .iter()
            .flat_map(|t| {
                self.cache
                    .get(&t.blanked)
                    .into_iter()
                    .flatten()
                    .map(|alert| vale::problem(t.line, t.field, t.text, alert))
            })
            .take(MOST)
            .collect();
        let set = call(
            "problems.set",
            json!({
                "document": document,
                "revision": revision,
                "set": "vale",
                "problems": problems
            }),
        );
        if set.is_ok() {
            self.checked.insert(document, revision);
            self.last_error = None;
        } else {
            self.checked.remove(&document);
        }
        Ok(())
    }
}

fn state() -> &'static Mutex<Plugin> {
    static STATE: OnceLock<Mutex<Plugin>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(Plugin::default()))
}

struct ValeWasm;

impl HikariPlugin for ValeWasm {
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        state().lock().unwrap().init()
    }

    fn run_command(id: &str, _args: Value, _context: Value) -> Result<Value, String> {
        match id {
            "check" => {
                state().lock().unwrap().check_all(true);
                Ok(Value::Null)
            }
            _ => Err(format!("unknown command: {id}")),
        }
    }

    fn on_event(name: &str, data: Value) -> Result<(), String> {
        state().lock().unwrap().on_event(name, &data);
        Ok(())
    }

    fn on_timer(id: u64, _last: bool) -> Result<(), String> {
        state().lock().unwrap().on_timer(id);
        Ok(())
    }
}

hikari_plugin_api::export_plugin!(ValeWasm);
