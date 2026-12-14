use serde_json::Value;

use crate::ass::{self, Line};
use crate::diff::{self, DiffResult};
use crate::marks::{self, Entry, Mark};

pub const MARK_LIMIT: usize = 20_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostError {
    pub code: String,
    pub message: String,
    pub data: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentMeta {
    pub document: i64,
    pub title: String,
    pub path: Option<String>,
    pub format: String,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSnapshot {
    pub document: i64,
    pub revision: u64,
    pub format: String,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VcsBranch {
    pub name: String,
    pub commit: String,
    pub current: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VcsTag {
    pub name: String,
    pub commit: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VcsCommit {
    pub commit: String,
    pub summary: String,
    pub author: String,
    pub time: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VcsRefs {
    pub branches: Vec<VcsBranch>,
    pub tags: Vec<VcsTag>,
    pub commits: Vec<VcsCommit>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VcsShow {
    pub commit: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompareDone {
    pub result: DiffResult,
    pub marks: Vec<Mark>,
    pub found: usize,
    pub entries: Vec<Entry>,
    pub commit: String,
    pub document: i64,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompareFailure {
    pub state: &'static str,
    pub error: Option<HostError>,
}

impl CompareFailure {
    pub fn state(state: &'static str) -> Self {
        Self { state, error: None }
    }

    pub fn with_error(state: &'static str, error: HostError) -> Self {
        Self {
            state,
            error: Some(error),
        }
    }
}

pub trait CompareHost {
    fn translate(&self, key: &str, args: &[String]) -> String;
    fn read_document(&mut self, document: Option<i64>) -> Result<DocumentSnapshot, HostError>;
    fn vcs_show(&mut self, ref_name: &str, document: Option<i64>) -> Result<VcsShow, HostError>;
    fn marks_clear(&mut self, document: Option<i64>) -> Result<(), HostError>;
    fn marks_set(&mut self, list: &[Mark], document: Option<i64>) -> Result<(), HostError>;
}

pub fn problem(err: Option<&HostError>) -> &'static str {
    let Some(err) = err else {
        return "failed";
    };
    if let Some(reason) = err
        .data
        .as_ref()
        .and_then(|d| d.get("reason"))
        .and_then(Value::as_str)
    {
        match reason {
            "no_git" => return "no_git",
            "no_repository" => return "no_repository",
            "unsafe_repository" => return "unsafe_repository",
            "no_path" => return "no_path",
            "no_file" => return "no_file",
            "no_ref" => return "no_ref",
            "timed_out" => return "timed_out",
            "too_large" => return "too_large",
            "not_text" => return "not_text",
            _ => {}
        }
    }
    if err.code == "not_granted" {
        return "not_granted";
    }
    "failed"
}

pub fn run<H>(
    host: &mut H,
    ref_name: &str,
    document: Option<i64>,
) -> Result<CompareDone, CompareFailure>
where
    H: CompareHost + ?Sized,
{
    let snapshot = host
        .read_document(document)
        .map_err(|err| CompareFailure::with_error("failed", err))?;

    if snapshot.format != "ass" {
        return Err(CompareFailure::state("not_ass"));
    }

    let shown = host
        .vcs_show(ref_name, Some(snapshot.document))
        .map_err(|err| {
            let state = problem(Some(&err));
            CompareFailure::with_error(state, err)
        })?;

    let Some(old) = ass::parse_lines(&shown.text) else {
        return Err(CompareFailure::state("not_ass_at_ref"));
    };

    let result = diff::compare(&old, &snapshot.lines);
    let mut list = marks::build(&result, &snapshot.lines, ref_name, |k, a| {
        host.translate(k, a)
    });
    let found = list.len();
    if found > MARK_LIMIT {
        list.truncate(MARK_LIMIT);
    }

    let _ = host.marks_clear(Some(snapshot.document));
    if !list.is_empty() {
        host.marks_set(&list, Some(snapshot.document))
            .map_err(|err| CompareFailure::with_error("failed", err))?;
    }

    let entries = marks::entries(&result, &snapshot.lines, |k, a| host.translate(k, a));
    Ok(CompareDone {
        result,
        marks: list,
        found,
        entries,
        commit: shown.commit,
        document: snapshot.document,
        revision: snapshot.revision,
    })
}
