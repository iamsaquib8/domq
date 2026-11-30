//! `domq diff A B`: a structural diff of two HTML documents.
//!
//! Each document becomes a normalized tree: elements with their attributes
//! as a set (sorted by name, the first of a repeated one; `class` as a set
//! of names), and text with its whitespace collapsed (as written inside
//! `<pre>` and `<textarea>`). Comments and the doctype are left out unless
//! asked for. Every node gets a hash of its whole subtree.
//!
//! The trees are compared top-down. At each pair of parents, their child
//! lists are aligned on those hashes with Myers' O((N+M)·D) algorithm, so
//! identical subtrees match in O(1) each. Each run of unmatched children is
//! then aligned again on a coarser key (the tag name, or "text"), and the
//! pairs this finds are compared in turn: their attributes, their text, and
//! (one level down) their children. What is left over was added or
//! removed.
//!
//! The cost is bounded: Myers stops after D edits, where D shrinks as the
//! lists grow and as a budget shared by the whole diff runs out; past it a
//! run is compared position by position, in linear time. A few edits in a
//! large document cost little more than reading it.

use std::borrow::Cow;
use std::collections::HashMap;

use domq::{Dom, LineIndex, NodeKind, NodeRef};

use crate::args::DiffOptions;
use crate::json;

/// Elements whose text is compared as written, whitespace included.
const PREFORMATTED: &[&str] = &["pre", "textarea", "listing", "plaintext", "xmp"];

/// The most edits Myers looks for in one list.
const MAX_EDITS: usize = 1000;

/// The work (list length × edits) all the Myers runs of one diff may do.
const WORK_BUDGET: usize = 50_000_000;

/// The longest HTML shown for an added or removed node, in characters.
const SHOWN_HTML: usize = 160;

/// What a normalized node is.
#[derive(Debug)]
enum Kind<'a> {
    Element {
        tag: &'a str,
        /// Sorted by name, each name once.
        attrs: Vec<(&'a str, Cow<'a, str>)>,
    },
    Text(String),
    Comment(String),
}

/// A node of a normalized tree.
#[derive(Debug)]
struct Node<'a> {
    /// The element, or the (first) DOM node of a text run or comment.
    dom: NodeRef<'a>,
    parent: Option<usize>,
    kind: Kind<'a>,
    children: Vec<usize>,
    /// A hash of the whole subtree.
    hash: u64,
    /// For an element: its place among its parent's element children with
    /// the same tag (1-based), and how many of them there are.
    nth: usize,
    of: usize,
    /// Text that keeps its whitespace.
    pre: bool,
}

/// A document as the diff sees it.
struct Tree<'a> {
    nodes: Vec<Node<'a>>,
    roots: Vec<usize>,
    lines: LineIndex<'a>,
    src: &'a str,
}

/// FNV-1a, 64 bits: a fast hash that is the same on every run and platform.
struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    /// `bytes` and a separator, so that `("ab", "c")` and `("a", "bc")`
    /// differ.
    fn field(&mut self, bytes: &[u8]) {
        self.write(bytes);
        self.write(&[0xff]);
    }
}

/// `text` with runs of ASCII whitespace as one space, trimmed.
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_ascii_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// A `class` value as a set: its names sorted, each once.
fn class_set(value: &str) -> String {
    let mut names: Vec<&str> = value.split_ascii_whitespace().collect();
    names.sort_unstable();
    names.dedup();
    names.join(" ")
}

impl<'a> Tree<'a> {
    fn new(dom: &'a Dom, src: &'a str, comments: bool) -> Tree<'a> {
        let mut tree = Tree {
            nodes: Vec::new(),
            roots: Vec::new(),
            lines: LineIndex::new(src),
            src,
        };
        // The normalized node of each DOM element, by `NodeId::index()`.
        let mut of_dom: Vec<Option<usize>> = vec![None; dom.len() + 1];
        // `nodes()` is in document order, parents first.
        for node in dom.nodes() {
            let parent = node
                .parent()
                .and_then(|p| of_dom.get(p.id().index()).copied().flatten());
            let pre = parent.is_some_and(|p| tree.nodes.get(p).is_some_and(|n| n.pre));
            let kind = match node.kind() {
                NodeKind::Element { tag } => {
                    let mut attrs: Vec<(&str, Cow<'_, str>)> = Vec::new();
                    for (name, value) in node.attributes() {
                        if attrs.iter().any(|(n, _)| *n == name) {
                            continue; // the first one counts
                        }
                        let value = if name == "class" {
                            Cow::Owned(class_set(value))
                        } else {
                            Cow::Borrowed(value)
                        };
                        attrs.push((name, value));
                    }
                    attrs.sort_by(|a, b| a.0.cmp(b.0));
                    Kind::Element { tag, attrs }
                }
                NodeKind::Text(text) => {
                    // A run of text, across the comments left out, is one.
                    let siblings = match parent {
                        Some(p) => tree.nodes.get(p).map(|n| &n.children),
                        None => Some(&tree.roots),
                    };
                    let last = siblings.and_then(|s| s.last().copied());
                    let blank = !pre && text.bytes().all(|b| b.is_ascii_whitespace());
                    if let Some(Node {
                        kind: Kind::Text(run),
                        ..
                    }) = last.and_then(|i| tree.nodes.get_mut(i))
                    {
                        run.push_str(if blank { " " } else { text });
                        continue;
                    }
                    // Whitespace between elements is no node at all (it
                    // would collapse to nothing).
                    if blank {
                        continue;
                    }
                    Kind::Text(text.to_string())
                }
                NodeKind::Comment(text) if comments => Kind::Comment(collapse(text)),
                NodeKind::Comment(_) | NodeKind::Doctype(_) => continue,
            };
            let index = tree.nodes.len();
            let is_pre =
                pre || matches!(kind, Kind::Element { tag, .. } if PREFORMATTED.contains(&tag));
            if matches!(kind, Kind::Element { .. })
                && let Some(slot) = of_dom.get_mut(node.id().index())
            {
                *slot = Some(index);
            }
            tree.nodes.push(Node {
                dom: node,
                parent,
                kind,
                children: Vec::new(),
                hash: 0,
                nth: 1,
                of: 1,
                pre: is_pre,
            });
            match parent.and_then(|p| tree.nodes.get_mut(p)) {
                Some(p) => p.children.push(index),
                None => tree.roots.push(index),
            }
        }
        tree.finish();
        tree
    }

    /// Normalize the text, drop what is left empty, and work out the hashes
    /// and `nth-of-type` places, children before parents.
    fn finish(&mut self) {
        for node in &mut self.nodes {
            if let Kind::Text(text) = &mut node.kind
                && !node.pre
            {
                *text = collapse(text);
            }
        }
        let empty = |nodes: &[Node<'_>], i: usize| {
            nodes
                .get(i)
                .is_some_and(|n| matches!(&n.kind, Kind::Text(t) if t.is_empty()))
        };
        // Children come after their parents, so this sees them first.
        for i in (0..self.nodes.len()).rev() {
            let mut children = std::mem::take(&mut self.nodes[i].children);
            children.retain(|&c| !empty(&self.nodes, c));
            let mut h = Fnv::new();
            match &self.nodes[i].kind {
                Kind::Element { tag, attrs } => {
                    h.field(b"E");
                    h.field(tag.as_bytes());
                    for (name, value) in attrs {
                        h.field(name.as_bytes());
                        h.field(value.as_bytes());
                    }
                }
                Kind::Text(text) => {
                    h.field(b"T");
                    h.field(text.as_bytes());
                }
                Kind::Comment(text) => {
                    h.field(b"C");
                    h.field(text.as_bytes());
                }
            }
            for &c in &children {
                h.write(&self.nodes.get(c).map_or(0, |n| n.hash).to_le_bytes());
            }
            self.nodes[i].hash = h.0;
            self.number(&children);
            self.nodes[i].children = children;
        }
        let mut roots = std::mem::take(&mut self.roots);
        roots.retain(|&r| !empty(&self.nodes, r));
        self.number(&roots);
        self.roots = roots;
    }

    /// Set `nth` and `of` on the elements among `siblings`.
    fn number(&mut self, siblings: &[usize]) {
        let tags: Vec<Option<&'a str>> = siblings
            .iter()
            .map(|&s| match self.nodes.get(s).map(|n| &n.kind) {
                Some(Kind::Element { tag, .. }) => Some(*tag),
                _ => None,
            })
            .collect();
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for &tag in tags.iter().flatten() {
            *counts.entry(tag).or_insert(0) += 1;
        }
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for (&s, tag) in siblings.iter().zip(&tags) {
            let Some(tag) = *tag else {
                continue;
            };
            let nth = seen.entry(tag).or_insert(0);
            *nth += 1;
            if let Some(node) = self.nodes.get_mut(s) {
                node.nth = *nth;
                node.of = counts.get(tag).copied().unwrap_or(1);
            }
        }
    }

    fn node(&self, i: usize) -> Option<&Node<'a>> {
        self.nodes.get(i)
    }

    fn hashes(&self, list: &[usize]) -> Vec<u64> {
        list.iter()
            .map(|&i| self.node(i).map_or(0, |n| n.hash))
            .collect()
    }

    /// What pairs a node with a changed one: its tag, or what it is.
    fn keys(&self, list: &[usize]) -> Vec<u64> {
        list.iter()
            .map(|&i| {
                let mut h = Fnv::new();
                match self.node(i).map(|n| &n.kind) {
                    Some(Kind::Element { tag, .. }) => h.field(tag.as_bytes()),
                    Some(Kind::Text(_)) => h.field(b"#text"),
                    Some(Kind::Comment(_)) | None => h.field(b"#comment"),
                }
                h.0
            })
            .collect()
    }

    /// The CSS path of node `i` (of its parent, for text): tag names from
    /// the top, `:nth-of-type(n)` where siblings share the tag, and no
    /// `html` in front.
    fn path(&self, i: usize) -> String {
        let mut parts: Vec<String> = Vec::new();
        let mut at = Some(i);
        while let Some(node) = at.and_then(|i| self.node(i)) {
            if let Kind::Element { tag, .. } = &node.kind {
                parts.push(if node.of > 1 {
                    format!("{tag}:nth-of-type({})", node.nth)
                } else {
                    tag.to_string()
                });
            }
            at = node.parent;
        }
        if parts.len() > 1 && parts.last().is_some_and(|top| top == "html") {
            parts.pop();
        }
        parts.reverse();
        if parts.is_empty() {
            "(top level)".to_string()
        } else {
            parts.join(" > ")
        }
    }

    /// The 1-based line where node `i` starts (for text, its first
    /// character that is not whitespace).
    fn line(&self, i: usize) -> Option<usize> {
        let node = self.node(i)?;
        let range = node.dom.source_range()?;
        let mut start = range.start;
        if !matches!(node.kind, Kind::Element { .. })
            && let Some(text) = self.src.get(range)
        {
            start += text.len() - text.trim_start().len();
        }
        Some(self.lines.line_col(start).0)
    }

    /// Node `i` as HTML: an element's markup as written out, text escaped,
    /// a comment.
    fn html(&self, i: usize) -> String {
        match self.node(i) {
            Some(Node {
                kind: Kind::Element { .. },
                dom,
                ..
            }) => dom.outer_html(),
            Some(Node {
                kind: Kind::Text(text),
                ..
            }) => text
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;"),
            Some(Node {
                kind: Kind::Comment(text),
                ..
            }) => format!("<!--{text}-->"),
            None => String::new(),
        }
    }
}

/// One step of an alignment of two lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    /// `a[i]` and `b[j]` match.
    Same(usize, usize),
    /// `a[i]` has no match.
    Del(usize),
    /// `b[j]` has no match.
    Ins(usize),
}

/// Align `a` and `b`: the longest common subsequence, as Myers finds it
/// within `budget` (which it spends), or else a position-by-position
/// alignment of what lies between their common prefix and suffix.
fn align(a: &[u64], b: &[u64], budget: &mut usize) -> Vec<Op> {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (a_rest, b_rest) = (
        a.get(prefix..).unwrap_or(&[]),
        b.get(prefix..).unwrap_or(&[]),
    );
    let suffix = a_rest
        .iter()
        .rev()
        .zip(b_rest.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let a_mid = a_rest.get(..a_rest.len() - suffix).unwrap_or(&[]);
    let b_mid = b_rest.get(..b_rest.len() - suffix).unwrap_or(&[]);

    let mut ops: Vec<Op> = (0..prefix).map(|i| Op::Same(i, i)).collect();
    let size = a_mid.len() + b_mid.len();
    let max_edits = MAX_EDITS.min(*budget / size.max(1));
    let (middle, edits) = match myers(a_mid, b_mid, max_edits) {
        Some((ops, edits)) => (ops, edits),
        None => (linear(a_mid, b_mid), max_edits),
    };
    *budget = budget.saturating_sub(size.saturating_mul(edits + 1));
    ops.extend(middle.into_iter().map(|op| match op {
        Op::Same(i, j) => Op::Same(prefix + i, prefix + j),
        Op::Del(i) => Op::Del(prefix + i),
        Op::Ins(j) => Op::Ins(prefix + j),
    }));
    let (a_end, b_end) = (prefix + a_mid.len(), prefix + b_mid.len());
    ops.extend((0..suffix).map(|k| Op::Same(a_end + k, b_end + k)));
    ops
}

/// Position by position: `a[k]` and `b[k]` match when they are equal; the
/// rest is deleted or inserted. Linear time.
fn linear(a: &[u64], b: &[u64]) -> Vec<Op> {
    let mut ops = Vec::with_capacity(a.len() + b.len());
    for k in 0..a.len().max(b.len()) {
        match (a.get(k), b.get(k)) {
            (Some(x), Some(y)) if x == y => ops.push(Op::Same(k, k)),
            (x, y) => {
                if x.is_some() {
                    ops.push(Op::Del(k));
                }
                if y.is_some() {
                    ops.push(Op::Ins(k));
                }
            }
        }
    }
    ops
}

/// Myers' greedy diff (1986): the shortest edit script of `a` into `b`, and
/// its number of edits, if that is at most `max_edits`. O((N+M)·D) time
/// and O(D²) memory.
fn myers(a: &[u64], b: &[u64], max_edits: usize) -> Option<(Vec<Op>, usize)> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let limit = max_edits.min(a.len() + b.len()) as isize;
    // `v[k + offset]`: how far (in `a`) the furthest path on diagonal
    // `k = x - y` reaches.
    let offset = limit + 1;
    let mut v = vec![0isize; (2 * limit + 3) as usize];
    let at = |v: &[isize], k: isize| v.get((k + offset) as usize).copied().unwrap_or(0);
    // `trace[d]`: `v` before round `d`, over diagonals `-d - 1..=d + 1`.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    for d in 0..=limit {
        trace.push((-d - 1..=d + 1).map(|k| at(&v, k)).collect());
        let mut k = -d;
        while k <= d {
            let mut x = if k == -d || (k != d && at(&v, k - 1) < at(&v, k + 1)) {
                at(&v, k + 1)
            } else {
                at(&v, k - 1) + 1
            };
            let mut y = x - k;
            while x < n && y < m && a.get(x as usize) == b.get(y as usize) {
                x += 1;
                y += 1;
            }
            if let Some(slot) = v.get_mut((k + offset) as usize) {
                *slot = x;
            }
            if x >= n && y >= m {
                return Some((backtrack(&trace, n, m), d as usize));
            }
            k += 2;
        }
    }
    None
}

/// The edit script, from the `v`s Myers recorded, walking back from the end.
fn backtrack(trace: &[Vec<isize>], n: isize, m: isize) -> Vec<Op> {
    let mut ops = Vec::new();
    let (mut x, mut y) = (n, m);
    for (d, v) in trace.iter().enumerate().rev() {
        let d = d as isize;
        let at = |k: isize| v.get((k + d + 1) as usize).copied().unwrap_or(0);
        let k = x - y;
        let prev_k = if k == -d || (k != d && at(k - 1) < at(k + 1)) {
            k + 1
        } else {
            k - 1
        };
        let prev_x = at(prev_k);
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            ops.push(Op::Same((x - 1) as usize, (y - 1) as usize));
            x -= 1;
            y -= 1;
        }
        if d > 0 {
            if x == prev_x {
                ops.push(Op::Ins((y - 1) as usize));
            } else {
                ops.push(Op::Del((x - 1) as usize));
            }
        }
        x = prev_x;
        y = prev_y;
    }
    ops.reverse();
    ops
}

/// One difference, by node index in the two trees.
#[derive(Debug)]
enum Change<'a> {
    /// Text (or a comment) that changed.
    Text { a: usize, b: usize },
    /// An element's attributes that changed: name, old and new value.
    Attrs {
        a: usize,
        b: usize,
        attrs: Vec<(&'a str, Option<&'a str>, Option<&'a str>)>,
    },
    /// A node only in B.
    Added { b: usize },
    /// A node only in A.
    Removed { a: usize },
}

/// What is left to do for one pair of parents.
enum Step<'a> {
    Emit(Change<'a>),
    /// Compare the children of `a` and `b`.
    Descend(usize, usize),
}

/// The differences between two trees, in document order.
fn compare<'a>(a: &'a Tree<'a>, b: &'a Tree<'a>) -> Vec<Change<'a>> {
    let mut budget = WORK_BUDGET;
    let mut changes = Vec::new();
    // A stack of the steps of each pair of parents being compared, so the
    // walk needs no recursion however deep the documents are.
    let mut stack: Vec<std::vec::IntoIter<Step<'a>>> =
        vec![steps(a, b, &a.roots, &b.roots, &mut budget).into_iter()];
    while let Some(top) = stack.last_mut() {
        match top.next() {
            None => {
                stack.pop();
            }
            Some(Step::Emit(change)) => changes.push(change),
            Some(Step::Descend(i, j)) => {
                if let (Some(x), Some(y)) = (a.node(i), b.node(j)) {
                    let next = steps(a, b, &x.children, &y.children, &mut budget);
                    stack.push(next.into_iter());
                }
            }
        }
    }
    changes
}

/// The steps comparing the lists `xs` (in `a`) and `ys` (in `b`).
fn steps<'a>(
    a: &'a Tree<'a>,
    b: &'a Tree<'a>,
    xs: &[usize],
    ys: &[usize],
    budget: &mut usize,
) -> Vec<Step<'a>> {
    let mut out = Vec::new();
    let ops = align(&a.hashes(xs), &b.hashes(ys), budget);
    // Runs of unmatched nodes between matches, paired up by key.
    let (mut dels, mut inss): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    for op in ops.into_iter().chain([Op::Same(usize::MAX, usize::MAX)]) {
        match op {
            Op::Del(i) => dels.extend(xs.get(i)),
            Op::Ins(j) => inss.extend(ys.get(j)),
            Op::Same(..) => {
                if !dels.is_empty() || !inss.is_empty() {
                    pair(a, b, &dels, &inss, budget, &mut out);
                    dels.clear();
                    inss.clear();
                }
            }
        }
    }
    out
}

/// The steps for a run of nodes removed from `a` (`dels`) and added in
/// `b` (`inss`): those of the same kind, in order, are one node changed.
fn pair<'a>(
    a: &'a Tree<'a>,
    b: &'a Tree<'a>,
    dels: &[usize],
    inss: &[usize],
    budget: &mut usize,
    out: &mut Vec<Step<'a>>,
) {
    for op in align(&a.keys(dels), &b.keys(inss), budget) {
        match op {
            Op::Del(i) => out.extend(dels.get(i).map(|&a| Step::Emit(Change::Removed { a }))),
            Op::Ins(j) => out.extend(inss.get(j).map(|&b| Step::Emit(Change::Added { b }))),
            Op::Same(i, j) => {
                let (Some(&i), Some(&j)) = (dels.get(i), inss.get(j)) else {
                    continue;
                };
                let (Some(x), Some(y)) = (a.node(i), b.node(j)) else {
                    continue;
                };
                if x.hash == y.hash {
                    continue; // equal after all (paired position by position)
                }
                match (&x.kind, &y.kind) {
                    (Kind::Element { attrs: xa, .. }, Kind::Element { attrs: ya, .. }) => {
                        let attrs = attr_changes(xa, ya);
                        if !attrs.is_empty() {
                            out.push(Step::Emit(Change::Attrs { a: i, b: j, attrs }));
                        }
                        if a.hashes(&x.children) != b.hashes(&y.children) {
                            out.push(Step::Descend(i, j));
                        }
                    }
                    _ => out.push(Step::Emit(Change::Text { a: i, b: j })),
                }
            }
        }
    }
}

/// The attributes that differ between two sorted attribute lists.
fn attr_changes<'a>(
    xa: &'a [(&'a str, Cow<'a, str>)],
    ya: &'a [(&'a str, Cow<'a, str>)],
) -> Vec<(&'a str, Option<&'a str>, Option<&'a str>)> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    loop {
        match (xa.get(i), ya.get(j)) {
            (None, None) => break,
            (Some((n, v)), None) => {
                out.push((*n, Some(v.as_ref()), None));
                i += 1;
            }
            (None, Some((n, v))) => {
                out.push((*n, None, Some(v.as_ref())));
                j += 1;
            }
            (Some((xn, xv)), Some((yn, yv))) => match xn.cmp(yn) {
                std::cmp::Ordering::Less => {
                    out.push((*xn, Some(xv.as_ref()), None));
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    out.push((*yn, None, Some(yv.as_ref())));
                    j += 1;
                }
                std::cmp::Ordering::Equal => {
                    if xv != yv {
                        out.push((*xn, Some(xv.as_ref()), Some(yv.as_ref())));
                    }
                    i += 1;
                    j += 1;
                }
            },
        }
    }
    out
}

/// What `domq diff` prints, and its exit code.
pub struct Outcome {
    pub output: String,
    pub code: u8,
}

/// Compare the documents `opts` names.
pub fn run(opts: &DiffOptions) -> Result<Outcome, String> {
    let read = |path: &str| crate::read_input(Some(path), opts.encoding.as_deref());
    let (src_a, src_b) = (read(&opts.a)?, read(&opts.b)?);
    let (dom_a, dom_b) = (domq::parse(&src_a), domq::parse(&src_b));
    let a = Tree::new(&dom_a, &src_a, opts.comments);
    let b = Tree::new(&dom_b, &src_b, opts.comments);
    let (name_a, name_b) = (
        crate::input_name(Some(&opts.a)),
        crate::input_name(Some(&opts.b)),
    );
    let changes = if a.hashes(&a.roots) == b.hashes(&b.roots) {
        Vec::new()
    } else {
        compare(&a, &b)
    };
    let code = u8::from(!changes.is_empty());
    let output = if opts.brief {
        if changes.is_empty() {
            String::new()
        } else {
            format!("Files {name_a} and {name_b} differ\n")
        }
    } else if opts.json {
        json_report(&a, &b, &changes)
    } else {
        text_report(&a, &b, &changes, name_a, name_b)
    };
    Ok(Outcome { output, code })
}

/// HTML on one line, its whitespace collapsed, cut at [`SHOWN_HTML`]
/// characters.
fn one_line(html: &str) -> String {
    let line = collapse(html);
    if line.chars().count() <= SHOWN_HTML {
        return line;
    }
    let mut cut: String = line.chars().take(SHOWN_HTML).collect();
    cut.push('…');
    cut
}

/// `name="value"`, or `name` for an empty value.
fn attr_text(name: &str, value: &str) -> String {
    if value.is_empty() {
        name.to_string()
    } else {
        format!(
            "{name}=\"{}\"",
            value.replace('&', "&amp;").replace('"', "&quot;")
        )
    }
}

/// Push `text`'s lines, each after `sign` and a space.
fn push_lines(out: &mut String, sign: char, text: &str) {
    for line in text.split('\n') {
        out.push(sign);
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
}

/// The `@@ -LINE +LINE @@ PATH: WHAT` line that starts a hunk.
fn header(out: &mut String, line_a: Option<usize>, line_b: Option<usize>, path: &str, what: &str) {
    out.push_str("@@");
    if let Some(line) = line_a {
        out.push_str(&format!(" -{line}"));
    }
    if let Some(line) = line_b {
        out.push_str(&format!(" +{line}"));
    }
    out.push_str(&format!(" @@ {path}: {what}\n"));
}

fn text_report(
    a: &Tree<'_>,
    b: &Tree<'_>,
    changes: &[Change<'_>],
    name_a: &str,
    name_b: &str,
) -> String {
    if changes.is_empty() {
        return String::new();
    }
    let mut out = format!("--- {name_a}\n+++ {name_b}\n");
    for change in changes {
        match change {
            Change::Text { a: i, b: j } => {
                let (Some(x), Some(y)) = (a.node(*i), b.node(*j)) else {
                    continue;
                };
                let what = match x.kind {
                    Kind::Comment(_) => "comment",
                    _ => "text",
                };
                header(&mut out, a.line(*i), b.line(*j), &b.path(*j), what);
                if let (
                    Kind::Text(old) | Kind::Comment(old),
                    Kind::Text(new) | Kind::Comment(new),
                ) = (&x.kind, &y.kind)
                {
                    push_lines(&mut out, '-', old);
                    push_lines(&mut out, '+', new);
                }
            }
            Change::Attrs { a: i, b: j, attrs } => {
                header(&mut out, a.line(*i), b.line(*j), &b.path(*j), "attributes");
                for (name, old, _) in attrs {
                    if let Some(old) = old {
                        push_lines(&mut out, '-', &attr_text(name, old));
                    }
                }
                for (name, _, new) in attrs {
                    if let Some(new) = new {
                        push_lines(&mut out, '+', &attr_text(name, new));
                    }
                }
            }
            Change::Added { b: j } => {
                header(&mut out, None, b.line(*j), &b.path(*j), "added");
                push_lines(&mut out, '+', &one_line(&b.html(*j)));
            }
            Change::Removed { a: i } => {
                header(&mut out, a.line(*i), None, &a.path(*i), "removed");
                push_lines(&mut out, '-', &one_line(&a.html(*i)));
            }
        }
    }
    out
}

fn json_report(a: &Tree<'_>, b: &Tree<'_>, changes: &[Change<'_>]) -> String {
    let line = |l: Option<usize>| l.map_or_else(|| "null".to_string(), |l| l.to_string());
    let mut items = Vec::new();
    for change in changes {
        match change {
            Change::Text { a: i, b: j } => {
                let (Some(x), Some(y)) = (a.node(*i), b.node(*j)) else {
                    continue;
                };
                let (what, old, new) = match (&x.kind, &y.kind) {
                    (Kind::Comment(old), Kind::Comment(new)) => ("comment", old, new),
                    (Kind::Text(old), Kind::Text(new)) => ("text", old, new),
                    _ => continue,
                };
                let mut obj = json::Object::default();
                obj.field("change", &json::string(what))
                    .field("path", &json::string(&b.path(*j)))
                    .field("line_a", &line(a.line(*i)))
                    .field("line_b", &line(b.line(*j)))
                    .field("old", &json::string(old))
                    .field("new", &json::string(new));
                items.push(obj.finish());
            }
            Change::Attrs { a: i, b: j, attrs } => {
                for (name, old, new) in attrs {
                    let mut obj = json::Object::default();
                    obj.field("change", &json::string("attribute"))
                        .field("path", &json::string(&b.path(*j)))
                        .field("line_a", &line(a.line(*i)))
                        .field("line_b", &line(b.line(*j)))
                        .field("name", &json::string(name))
                        .field("old", &json::opt_string(*old))
                        .field("new", &json::opt_string(*new));
                    items.push(obj.finish());
                }
            }
            Change::Added { b: j } => {
                let mut obj = json::Object::default();
                obj.field("change", &json::string("added"))
                    .field("path", &json::string(&b.path(*j)))
                    .field("line_a", "null")
                    .field("line_b", &line(b.line(*j)))
                    .field("html", &json::string(&b.html(*j)));
                items.push(obj.finish());
            }
            Change::Removed { a: i } => {
                let mut obj = json::Object::default();
                obj.field("change", &json::string("removed"))
                    .field("path", &json::string(&a.path(*i)))
                    .field("line_a", &line(a.line(*i)))
                    .field("line_b", "null")
                    .field("html", &json::string(&a.html(*i)));
                items.push(obj.finish());
            }
        }
    }
    format!("{}\n", json::array(items))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Apply `ops` to check they turn `a` into `b`, matching only equals.
    fn check(a: &[u64], b: &[u64], ops: &[Op]) {
        let (mut i, mut j) = (0, 0);
        for &op in ops {
            match op {
                Op::Same(x, y) => {
                    assert_eq!((x, y), (i, j));
                    assert_eq!(a[x], b[y]);
                    i += 1;
                    j += 1;
                }
                Op::Del(x) => {
                    assert_eq!(x, i);
                    i += 1;
                }
                Op::Ins(y) => {
                    assert_eq!(y, j);
                    j += 1;
                }
            }
        }
        assert_eq!((i, j), (a.len(), b.len()));
    }

    fn same(ops: &[Op]) -> usize {
        ops.iter().filter(|op| matches!(op, Op::Same(..))).count()
    }

    #[test]
    fn myers_finds_the_longest_common_subsequence() {
        for (a, b, lcs) in [
            (&[1, 2, 3][..], &[1, 2, 3][..], 3),
            (&[], &[1, 2], 0),
            (&[1, 2], &[], 0),
            (&[1, 2, 3, 4, 5], &[1, 3, 5], 3),
            (&[1, 3, 5], &[1, 2, 3, 4, 5], 3),
            // The classic: ABCABBA -> CBABAC has an LCS of 4.
            (&[1, 2, 3, 1, 2, 2, 1], &[3, 2, 1, 2, 1, 3], 4),
            (&[1, 2, 3], &[4, 5, 6], 0),
        ] {
            let mut budget = WORK_BUDGET;
            let ops = align(a, b, &mut budget);
            check(a, b, &ops);
            assert_eq!(same(&ops), lcs, "{a:?} {b:?}");
            let (direct, edits) = myers(a, b, 100).expect("within the limit");
            check(a, b, &direct);
            assert_eq!(same(&direct), lcs);
            assert_eq!(edits, a.len() + b.len() - 2 * lcs);
        }
    }

    #[test]
    fn large_inputs_stay_bounded() {
        // Two long, entirely different lists: past the edit limit, the
        // middle is compared position by position.
        let a: Vec<u64> = (0..200_000).collect();
        let b: Vec<u64> = (1_000_000..1_200_000).collect();
        assert_eq!(myers(&a, &b, 10), None);
        let mut budget = WORK_BUDGET;
        let ops = align(&a, &b, &mut budget);
        check(&a, &b, &ops);
        // One insertion in a long list is found exactly.
        let mut c = a.clone();
        c.insert(100_000, 7);
        let mut budget = WORK_BUDGET;
        let ops = align(&a, &c, &mut budget);
        check(&a, &c, &ops);
        assert_eq!(same(&ops), a.len());
    }

    fn changes(a: &str, b: &str) -> String {
        let (da, db) = (domq::parse(a), domq::parse(b));
        let (ta, tb) = (Tree::new(&da, a, false), Tree::new(&db, b, false));
        text_report(&ta, &tb, &compare(&ta, &tb), "a", "b")
    }

    #[test]
    fn formatting_is_not_a_change() {
        for (a, b) in [
            (
                "<p class='x y' id=a>Hi  there</p>",
                "<p id=\"a\" class=\"y x\">\n  Hi there\n</p>",
            ),
            (
                "<ul><li>a</li><li>b</li></ul>",
                "<ul>\n  <li>a</li>\n  <li>b</li>\n</ul>",
            ),
            ("<p>Hello<!-- -->World</p>", "<p>HelloWorld</p>"),
            ("<!doctype html><p>x</p>", "<p>x</p><!-- built -->"),
            ("<p a=1 a=2>x</p>", "<p a=1>x</p>"),
        ] {
            assert_eq!(changes(a, b), "", "{a} | {b}");
        }
        // But whitespace in <pre> is content.
        assert_ne!(changes("<pre>a  b</pre>", "<pre>a b</pre>"), "");
    }

    #[test]
    fn typical_template_changes() {
        let a = "<main>\n<h1>Hello</h1>\n<p>One</p>\n<p class=intro>Two</p>\n<ul><li>a</li><li>b</li></ul>\n</main>\n<footer><p>(c) 2025</p></footer>";
        let b = "<main>\n<h1>Hello, world</h1>\n<p>One</p>\n<p class=lead hidden>Two</p>\n<ul><li>a</li><li>b</li><li>c</li></ul>\n</main>\n<footer></footer>";
        assert_eq!(
            changes(a, b),
            "--- a\n+++ b\n\
             @@ -2 +2 @@ main > h1: text\n- Hello\n+ Hello, world\n\
             @@ -4 +4 @@ main > p:nth-of-type(2): attributes\n- class=\"intro\"\n+ class=\"lead\"\n+ hidden\n\
             @@ +5 @@ main > ul > li:nth-of-type(3): added\n+ <li>c</li>\n\
             @@ -7 @@ footer > p: removed\n- <p>(c) 2025</p>\n"
        );
    }

    #[test]
    fn replaced_and_moved_elements() {
        // Another tag is a removal and an addition.
        assert_eq!(
            changes("<div><p>x</p></div>", "<div><section>x</section></div>"),
            "--- a\n+++ b\n@@ -1 @@ div > p: removed\n- <p>x</p>\n@@ +1 @@ div > section: added\n+ <section>x</section>\n"
        );
        // A changed item among equal ones is paired with its old self.
        assert_eq!(
            changes("<ul><li>a<li>b<li>c</ul>", "<ul><li>a<li>B<li>c</ul>"),
            "--- a\n+++ b\n@@ -1 +1 @@ ul > li:nth-of-type(2): text\n- b\n+ B\n"
        );
    }

    #[test]
    fn deep_documents_do_not_recurse() {
        let deep = |leaf: &str| {
            format!(
                "{}{leaf}{}",
                "<div>".repeat(50_000),
                "</div>".repeat(50_000)
            )
        };
        let out = changes(&deep("a"), &deep("b"));
        assert!(
            out.ends_with("- a\n+ b\n"),
            "{}",
            &out[..200.min(out.len())]
        );
    }
}
