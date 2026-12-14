use std::collections::{BTreeMap, HashMap};

use crate::ass::Line;

const SMALL_BLOCK: usize = 40_000;
const WINDOW: usize = 8;
const SIMILAR: f64 = 0.5;

pub const FIELDS: &[&str] = &[
    "text", "time", "style", "actor", "layer", "margins", "effect", "comment",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineStatus {
    Added,
    Changed {
        fields: Vec<&'static str>,
        moved: bool,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffResult {
    pub status: HashMap<usize, LineStatus>,
    pub removed_above: HashMap<usize, usize>,
    pub removed_below: usize,
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
}

fn line_key(line: &Line) -> String {
    format!(
        "{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}",
        if line.comment { "1" } else { "0" },
        line.layer,
        line.start,
        line.end,
        line.style,
        line.actor,
        line.margin_l,
        line.margin_r,
        line.margin_v,
        line.effect,
        line.text,
    )
}

fn differences(old: &Line, new: &Line) -> Vec<&'static str> {
    let mut fields = Vec::new();
    if old.text != new.text {
        fields.push("text");
    }
    if old.start != new.start || old.end != new.end {
        fields.push("time");
    }
    if old.style != new.style {
        fields.push("style");
    }
    if old.actor != new.actor {
        fields.push("actor");
    }
    if old.layer != new.layer {
        fields.push("layer");
    }
    if old.margin_l != new.margin_l || old.margin_r != new.margin_r || old.margin_v != new.margin_v
    {
        fields.push("margins");
    }
    if old.effect != new.effect {
        fields.push("effect");
    }
    if old.comment != new.comment {
        fields.push("comment");
    }
    fields
}

fn longest_increasing(seq: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut tails: Vec<usize> = Vec::new();
    let mut links: Vec<Option<usize>> = vec![None; seq.len()];
    for (n, &(_, y)) in seq.iter().enumerate() {
        let mut lo = 0usize;
        let mut hi = tails.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if seq[tails[mid]].1 < y {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo == tails.len() {
            tails.push(n);
        } else {
            tails[lo] = n;
        }
        links[n] = (lo > 0).then(|| tails[lo - 1]);
    }
    let mut chain = Vec::new();
    let mut current = tails.last().copied();
    while let Some(idx) = current {
        chain.push(seq[idx]);
        current = links[idx];
    }
    chain.reverse();
    chain
}

fn small_lcs(
    a: &[String],
    b: &[String],
    alo: usize,
    ahi: usize,
    blo: usize,
    bhi: usize,
    matched: &mut [Option<usize>],
) {
    let n = ahi - alo;
    let m = bhi - blo;
    let width = m + 1;
    let mut table = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let v = if a[alo + i] == b[blo + j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
            table[i * width + j] = v;
        }
    }
    let mut i = 0;
    let mut j = 0;
    while i < n && j < m {
        if a[alo + i] == b[blo + j] {
            matched[alo + i] = Some(blo + j);
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
}

fn common_subsequence(a: &[String], b: &[String]) -> Vec<Option<usize>> {
    let mut matched = vec![None; a.len()];
    let mut stack = vec![(0usize, a.len(), 0usize, b.len())];

    while let Some((mut alo, mut ahi, mut blo, mut bhi)) = stack.pop() {
        while alo < ahi && blo < bhi && a[alo] == b[blo] {
            matched[alo] = Some(blo);
            alo += 1;
            blo += 1;
        }
        while alo < ahi && blo < bhi && a[ahi - 1] == b[bhi - 1] {
            matched[ahi - 1] = Some(bhi - 1);
            ahi -= 1;
            bhi -= 1;
        }
        if alo >= ahi || blo >= bhi {
            continue;
        }

        let mut count_a: HashMap<&str, usize> = HashMap::new();
        let mut count_b: HashMap<&str, usize> = HashMap::new();
        let mut pos_b: HashMap<&str, usize> = HashMap::new();
        for item in &a[alo..ahi] {
            *count_a.entry(item.as_str()).or_insert(0) += 1;
        }
        for (offset, item) in b[blo..bhi].iter().enumerate() {
            let j = blo + offset;
            *count_b.entry(item.as_str()).or_insert(0) += 1;
            pos_b.insert(item.as_str(), j);
        }

        let mut seq = Vec::new();
        for (offset, item) in a[alo..ahi].iter().enumerate() {
            let k = item.as_str();
            if count_a.get(k) == Some(&1) && count_b.get(k) == Some(&1) {
                seq.push((alo + offset, pos_b[k]));
            }
        }

        if seq.is_empty() {
            if (ahi - alo).saturating_mul(bhi - blo) <= SMALL_BLOCK {
                small_lcs(a, b, alo, ahi, blo, bhi, &mut matched);
            }
        } else {
            let mut pi = alo;
            let mut pj = blo;
            for (i, j) in longest_increasing(&seq) {
                matched[i] = Some(j);
                stack.push((pi, i, pj, j));
                pi = i + 1;
                pj = j + 1;
            }
            stack.push((pi, ahi, pj, bhi));
        }
    }
    matched
}

fn bigrams(s: &str) -> (HashMap<(u8, u8), usize>, usize) {
    let bytes = s.as_bytes();
    let limit = bytes.len().min(400);
    let mut set = HashMap::new();
    let mut total = 0;
    for pair in bytes[..limit].windows(2) {
        *set.entry((pair[0], pair[1])).or_insert(0) += 1;
        total += 1;
    }
    (set, total)
}

fn similarity(x: &str, y: &str) -> f64 {
    if x == y {
        return 1.0;
    }
    let (sx, nx) = bigrams(x);
    let (sy, ny) = bigrams(y);
    if nx + ny == 0 {
        return 0.0;
    }
    let mut shared = 0usize;
    for (g, c) in &sx {
        if let Some(&d) = sy.get(g) {
            shared += (*c).min(d);
        }
    }
    (2 * shared) as f64 / (nx + ny) as f64
}

fn same_slot(o: &Line, n: &Line) -> bool {
    o.start == n.start && o.end == n.end && o.style == n.style
}

fn compute_gaps(matched: &[Option<usize>]) -> Vec<usize> {
    let mut gap = Vec::with_capacity(matched.len());
    let mut g = 1usize;
    for slot in matched {
        gap.push(g);
        if slot.is_some() {
            g += 1;
        }
    }
    gap
}

struct MatchState<'a> {
    old: &'a [Line],
    new: &'a [Line],
    a: &'a [String],
    b: &'a [String],
    gap_old: Vec<usize>,
    gap_new: Vec<usize>,
    pair: Vec<Option<usize>>,
    paired: Vec<Option<usize>>,
    moved: Vec<bool>,
}

impl<'a> MatchState<'a> {
    fn link(&mut self, i: usize, j: usize) {
        self.pair[i] = Some(j);
        self.paired[j] = Some(i);
        self.moved[j] = self.gap_old[i] != self.gap_new[j];
    }

    fn pool<F>(&mut self, field: F)
    where
        F: Fn(&'a Line, &'a str) -> &'a str,
    {
        let mut by_old: HashMap<&'a str, Vec<usize>> = HashMap::new();
        let mut by_new_count: HashMap<&'a str, usize> = HashMap::new();

        for i in 0..self.a.len() {
            if self.pair[i].is_none() {
                let k = field(&self.old[i], &self.a[i]);
                by_old.entry(k).or_default().push(i);
            }
        }
        for j in 0..self.b.len() {
            if self.paired[j].is_none() {
                let k = field(&self.new[j], &self.b[j]);
                *by_new_count.entry(k).or_insert(0) += 1;
            }
        }
        for j in 0..self.b.len() {
            if self.paired[j].is_none() {
                let k = field(&self.new[j], &self.b[j]);
                if let Some(candidates) = by_old.get_mut(k)
                    && !candidates.is_empty()
                {
                    let mut pick = candidates
                        .iter()
                        .position(|&i| self.gap_old[i] == self.gap_new[j]);
                    if pick.is_none() && candidates.len() == 1 && by_new_count.get(k) == Some(&1) {
                        pick = Some(0);
                    }
                    if let Some(idx) = pick {
                        let i = candidates.remove(idx);
                        self.link(i, j);
                    }
                }
            }
        }
    }
}

pub fn compare(old: &[Line], new: &[Line]) -> DiffResult {
    let a: Vec<String> = old.iter().map(line_key).collect();
    let b: Vec<String> = new.iter().map(line_key).collect();

    let pair = common_subsequence(&a, &b);
    let mut paired = vec![None; b.len()];
    for (i, &slot) in pair.iter().enumerate() {
        if let Some(j) = slot {
            paired[j] = Some(i);
        }
    }

    let gap_old = compute_gaps(&pair);
    let gap_new = compute_gaps(&paired);
    let mut anchors_new: HashMap<usize, usize> = HashMap::new();
    for (j, slot) in paired.iter().enumerate() {
        if slot.is_some() {
            anchors_new.insert(gap_new[j], j + 1);
        }
    }

    let mut state = MatchState {
        old,
        new,
        a: &a,
        b: &b,
        gap_old,
        gap_new,
        pair,
        paired,
        moved: vec![false; b.len()],
    };
    state.pool(|_, k| k);
    state.pool(|line, _| line.text.as_str());

    let mut loose_old: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut loose_new: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..a.len() {
        if state.pair[i].is_none() {
            loose_old.entry(state.gap_old[i]).or_default().push(i);
        }
    }
    for j in 0..b.len() {
        if state.paired[j].is_none() {
            loose_new.entry(state.gap_new[j]).or_default().push(j);
        }
    }

    for (g, js) in loose_new {
        let Some(is) = loose_old.get(&g) else {
            continue;
        };
        if is.len() == 1 && js.len() == 1 {
            state.link(is[0], js[0]);
        } else {
            let mut from = 0usize;
            for j in js {
                let mut best: Option<usize> = None;
                let mut best_score = SIMILAR;
                let end = is.len().min(from + WINDOW);
                for (n, &i) in is.iter().enumerate().take(end).skip(from) {
                    let score = if same_slot(&old[i], &new[j]) {
                        1.0
                    } else {
                        similarity(&old[i].text, &new[j].text)
                    };
                    if score >= best_score {
                        best = Some(n);
                        best_score = score;
                    }
                }
                if let Some(best_idx) = best {
                    state.link(is[best_idx], j);
                    from = best_idx + 1;
                }
            }
        }
    }

    let mut result = DiffResult::default();
    for j in 0..b.len() {
        match state.paired[j] {
            None => {
                result.status.insert(j, LineStatus::Added);
                result.added += 1;
            }
            Some(i) if a[i] != b[j] || state.moved[j] => {
                result.status.insert(
                    j,
                    LineStatus::Changed {
                        fields: differences(&old[i], &new[j]),
                        moved: state.moved[j],
                    },
                );
                result.changed += 1;
            }
            Some(_) => {}
        }
    }

    let mut previous = 0usize;
    for (i, &slot) in state.pair.iter().enumerate() {
        if let Some(j) = slot {
            if state.gap_new[j] == state.gap_old[i] {
                previous = j + 1;
            }
        } else {
            let anchor = anchors_new
                .get(&(state.gap_old[i] - 1))
                .copied()
                .unwrap_or(0);
            let target = previous.max(anchor) + 1;
            result.removed += 1;
            if target > b.len() {
                result.removed_below += 1;
            } else {
                *result.removed_above.entry(target - 1).or_insert(0) += 1;
            }
        }
    }

    result
}
