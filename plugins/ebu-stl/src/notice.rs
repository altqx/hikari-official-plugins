use crate::stl::Report;

fn join_rows<F>(list: &[i64], t: &mut F) -> String
where
    F: FnMut(&str, &[String]) -> String,
{
    let sep = t("separator", &[]);
    list.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(&sep)
}

pub fn text<F>(report: &Report, mut t: F) -> Option<String>
where
    F: FnMut(&str, &[String]) -> String,
{
    let mut parts = Vec::new();
    match report.cut.len() {
        0 => {}
        1 => {
            let rows = join_rows(&report.cut, &mut t);
            parts.push(t("cut.one", &[rows]));
        }
        _ => {
            let rows = join_rows(&report.cut, &mut t);
            parts.push(t("cut.many", &[rows]));
        }
    }
    match report.unsupported.len() {
        0 => {}
        1 => {
            let rows = join_rows(&report.unsupported, &mut t);
            parts.push(t("unsupported.one", &[rows]));
        }
        _ => {
            let rows = join_rows(&report.unsupported, &mut t);
            parts.push(t("unsupported.many", &[rows]));
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}
