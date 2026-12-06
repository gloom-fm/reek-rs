//! The `parser` gem's syntax tree, as Reek 6.5.0 builds and dresses it.
//!
//! Nodes live in an arena ([`Tree`]) and are referred to by [`NodeId`]. Each
//! node has a type (`:send`, `:def`, ...), children (nodes or literal values)
//! and a source map reduced to what Reek reads: the expression range, the
//! `begin`/`end` ranges the builder inspects, and whether the map is a
//! `Source::Map::Heredoc`. Ranges are byte offsets into the CRLF-normalized
//! source; the `parser` gem counts characters, which orders and slices the
//! same way.
//!
//! Node equality is `AST::Node#eql?`: same type and `eql?` children, without
//! locations. Reek relies on it in three places: `Comment.associate` keys
//! comments by node, `DuplicateMethodCall` counts calls by node, and
//! `RepeatedConditional` counts conditions by node.

use std::hash::{Hash, Hasher};

/// A node in a [`Tree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

/// `Parser::Source::Range`: byte offsets `start..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub start: u32,
    pub end: u32,
}

impl Range {
    pub fn new(start: u32, end: u32) -> Self {
        Range { start, end }
    }

    /// `Range#join`: from the smaller start to the larger end.
    pub fn join(self, other: Range) -> Range {
        Range { start: self.start.min(other.start), end: self.end.max(other.end) }
    }
}

/// The parts of a `Parser::Source::Map` that Reek or the builder read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Loc {
    pub expression: Option<Range>,
    /// `loc.begin` of a collection map (opening token).
    pub begin: Option<Range>,
    /// `loc.end` of a collection map (closing token).
    pub end: Option<Range>,
    /// The map is a `Source::Map::Heredoc`.
    pub heredoc: bool,
}

impl Loc {
    pub fn expr(expression: Option<Range>) -> Self {
        Loc { expression, ..Loc::default() }
    }
}

/// A child of a node: another node or a literal value.
#[derive(Clone, Debug)]
pub enum Child {
    Node(NodeId),
    Nil,
    /// A Symbol, as the bytes of its name.
    Sym(Box<[u8]>),
    /// A String's bytes.
    Str(Box<[u8]>),
    /// An Integer in decimal (`Integer#to_s`).
    Int(Box<str>),
    Float(f64),
    /// A Rational, as `Rational#to_s`.
    Rational(Box<str>),
    /// A Complex, as `Complex#to_s`.
    Complex(Box<str>),
}

impl Child {
    pub fn node(&self) -> Option<NodeId> {
        match self {
            Child::Node(id) => Some(*id),
            _ => None,
        }
    }

    pub fn sym(&self) -> Option<&[u8]> {
        match self {
            Child::Sym(name) => Some(name),
            _ => None,
        }
    }

    pub fn is_nil(&self) -> bool {
        matches!(self, Child::Nil)
    }

    pub fn sym_name(name: &[u8]) -> Child {
        Child::Sym(name.into())
    }
}

/// One node's data.
#[derive(Clone, Debug)]
pub struct NodeData {
    pub ty: &'static str,
    pub children: Vec<Child>,
    /// `None` for nodes built without a source map (the inner
    /// `(const nil :Encoding)` of `__ENCODING__`, Reek's `(empty)` root).
    pub loc: Option<Loc>,
    /// Indexes into [`Tree::comments`] of the comments Reek attached.
    pub comments: Vec<usize>,
    /// For a `str` in a `<<~` heredoc: its string before dedenting. The
    /// parser gem dedents heredoc strings in place after their nodes have
    /// computed their hashes, so `Hash` lookups (comment association) hash
    /// this value while `eql?` compares the dedented one.
    pub hashed_value: Option<Box<[u8]>>,
    hash: u64,
}

/// A source comment (`Parser::Source::Comment`).
#[derive(Clone, Debug)]
pub struct Comment {
    pub range: Range,
    /// The comment's source text, `#` included.
    pub text: Vec<u8>,
}

/// A parsed file: the source, its nodes, its comments and the root node.
#[derive(Debug, Default)]
pub struct Tree {
    pub source: Vec<u8>,
    pub nodes: Vec<NodeData>,
    pub comments: Vec<Comment>,
    /// `None` when the file has no code (Reek dresses it as `(empty)`).
    pub root: Option<NodeId>,
    /// The parser's buffer is `ASCII-8BIT`, so it counts positions in bytes
    /// rather than characters.
    pub binary: bool,
    line_starts: Vec<u32>,
}

/// The `type` of the `(empty)` node Reek uses for a file without code.
pub const EMPTY: &str = "empty";

impl Tree {
    pub fn new(source: Vec<u8>) -> Self {
        let mut line_starts = vec![0];
        for (index, byte) in source.iter().enumerate() {
            if *byte == b'\n' {
                line_starts.push(index as u32 + 1);
            }
        }
        Tree { source, nodes: Vec::new(), comments: Vec::new(), root: None, binary: false, line_starts }
    }

    // ------------------------------------------------------------------
    // Building

    /// `AST::Node.new(type, children, location: loc)`.
    pub fn add(&mut self, ty: &'static str, children: Vec<Child>, loc: Option<Loc>) -> NodeId {
        let hash = self.structural_hash(ty, &children);
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(NodeData { ty, children, loc, comments: Vec::new(), hashed_value: None, hash });
        id
    }

    fn structural_hash(&self, ty: &str, children: &[Child]) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        ty.hash(&mut hasher);
        for child in children {
            self.child_hash(child).hash(&mut hasher);
        }
        hasher.finish()
    }

    /// One child's contribution to its node's structural hash.
    pub fn child_hash(&self, child: &Child) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        match child {
            Child::Node(id) => {
                0u8.hash(&mut hasher);
                self.nodes[id.0 as usize].hash.hash(&mut hasher);
            }
            Child::Nil => 1u8.hash(&mut hasher),
            Child::Sym(name) => {
                2u8.hash(&mut hasher);
                name.hash(&mut hasher);
            }
            Child::Str(bytes) => {
                3u8.hash(&mut hasher);
                bytes.hash(&mut hasher);
            }
            Child::Int(digits) => {
                4u8.hash(&mut hasher);
                digits.hash(&mut hasher);
            }
            // 0.0 and -0.0 are eql? in Ruby and hash alike.
            Child::Float(value) => {
                5u8.hash(&mut hasher);
                let normalized = if *value == 0.0 { 0.0f64 } else { *value };
                normalized.to_bits().hash(&mut hasher);
            }
            Child::Rational(text) => {
                6u8.hash(&mut hasher);
                text.hash(&mut hasher);
            }
            Child::Complex(text) => {
                7u8.hash(&mut hasher);
                text.hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    /// `node.updated(type, children, location: loc)`: a new node; `None`
    /// keeps the old value.
    pub fn updated(
        &mut self,
        id: NodeId,
        ty: Option<&'static str>,
        children: Option<Vec<Child>>,
        loc: Option<Option<Loc>>,
    ) -> NodeId {
        let node = &self.nodes[id.0 as usize];
        let ty = ty.unwrap_or(node.ty);
        let children = children.unwrap_or_else(|| node.children.clone());
        let loc = loc.unwrap_or(node.loc);
        self.add(ty, children, loc)
    }

    // ------------------------------------------------------------------
    // Reading

    pub fn node(&self, id: NodeId) -> &NodeData {
        &self.nodes[id.0 as usize]
    }

    pub fn ty(&self, id: NodeId) -> &'static str {
        self.nodes[id.0 as usize].ty
    }

    pub fn children(&self, id: NodeId) -> &[Child] {
        &self.nodes[id.0 as usize].children
    }

    /// `children[index]` when it is a node.
    pub fn child_node(&self, id: NodeId, index: usize) -> Option<NodeId> {
        self.children(id).get(index).and_then(Child::node)
    }

    /// The node children, in order (`each_sexp`).
    pub fn child_nodes(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.children(id).iter().filter_map(Child::node)
    }

    pub fn loc(&self, id: NodeId) -> Option<&Loc> {
        self.nodes[id.0 as usize].loc.as_ref()
    }

    pub fn expression(&self, id: NodeId) -> Option<Range> {
        self.loc(id).and_then(|loc| loc.expression)
    }

    /// The 1-based line containing byte `offset` (`Buffer#line_for_position`).
    pub fn line_for(&self, offset: u32) -> usize {
        match self.line_starts.binary_search(&offset) {
            Ok(index) => index + 1,
            Err(index) => index,
        }
    }

    /// `Reek::AST::Node#line`: `loc && loc.line`.
    pub fn line(&self, id: NodeId) -> Option<usize> {
        self.expression(id).map(|range| self.line_for(range.start))
    }

    /// `loc.last_line`.
    pub fn last_line(&self, id: NodeId) -> Option<usize> {
        self.expression(id).map(|range| self.line_for(range.end))
    }

    pub fn slice(&self, range: Range) -> &[u8] {
        &self.source[range.start as usize..range.end as usize]
    }

    /// `loc.expression.source`.
    pub fn expression_source(&self, id: NodeId) -> Option<&[u8]> {
        self.expression(id).map(|range| self.slice(range))
    }

    /// `AST::Node#eql?`: same type and equal children, ignoring locations.
    pub fn eql(&self, a: NodeId, b: NodeId) -> bool {
        if a == b {
            return true;
        }
        let (left, right) = (self.node(a), self.node(b));
        if left.hash != right.hash || left.ty != right.ty || left.children.len() != right.children.len() {
            return false;
        }
        left.children.iter().zip(&right.children).all(|pair| match pair {
            (Child::Node(x), Child::Node(y)) => self.eql(*x, *y),
            (Child::Nil, Child::Nil) => true,
            (Child::Sym(x), Child::Sym(y)) => x == y,
            (Child::Str(x), Child::Str(y)) => x == y,
            (Child::Int(x), Child::Int(y)) => x == y,
            (Child::Float(x), Child::Float(y)) => x == y,
            (Child::Rational(x), Child::Rational(y)) => x == y,
            (Child::Complex(x), Child::Complex(y)) => x == y,
            _ => false,
        })
    }

    /// The structural hash used with [`Tree::eql`].
    pub fn node_hash(&self, id: NodeId) -> u64 {
        self.node(id).hash
    }

    /// `Reek::AST::Node#each_node(target_types, ignoring)`: a depth-first
    /// search yielding nodes of the target types, not descending into
    /// ignored types (the root is descended into unless it is a yielded
    /// ignored type).
    pub fn each_node(&self, root: NodeId, targets: &[&str], ignoring: &[&str]) -> Vec<NodeId> {
        let mut found = Vec::new();
        let ty = self.ty(root);
        if targets.contains(&ty) {
            found.push(root);
            if ignoring.contains(&ty) {
                return found;
            }
        }
        for child in self.child_nodes(root) {
            self.look_for_recurse(child, targets, ignoring, &mut found);
        }
        found
    }

    fn look_for_recurse(&self, id: NodeId, targets: &[&str], ignoring: &[&str], found: &mut Vec<NodeId>) {
        let ty = self.ty(id);
        if targets.contains(&ty) {
            found.push(id);
        }
        if ignoring.contains(&ty) {
            return;
        }
        for child in self.child_nodes(id) {
            self.look_for_recurse(child, targets, ignoring, found);
        }
    }

    /// `Reek::AST::Node#format_to_ruby`: the expression's source, stripped
    /// line by line; two lines joined with `; `, more shown as
    /// `first ... last`.
    pub fn format_to_ruby(&self, id: NodeId) -> Vec<u8> {
        let Some(source) = self.expression_source(id) else {
            return self.to_sexp(id).into_bytes();
        };
        // String#split("\n") drops trailing empty fields, then each is stripped.
        let mut fields: Vec<&[u8]> = source.split(|byte| *byte == b'\n').collect();
        while fields.last().is_some_and(|field| field.is_empty()) {
            fields.pop();
        }
        let lines: Vec<&[u8]> = fields.into_iter().map(ruby_strip).collect();
        match lines.len() {
            // `[lines.first, lines.last].join(' ... ')` with no lines.
            0 => b" ... ".to_vec(),
            1 => lines[0].to_vec(),
            2 => [lines[0], b"; ", lines[1]].concat(),
            _ => [lines[0], b" ... ", lines[lines.len() - 1]].concat(),
        }
    }

    /// `Parser::AST::Node#to_s` (`to_sexp`): `(type child...)` with node
    /// children on their own lines, indented two spaces per level, and other
    /// children printed with `inspect`.
    pub fn to_sexp(&self, id: NodeId) -> String {
        self.to_sexp_indented(id, 0)
    }

    fn to_sexp_indented(&self, id: NodeId, indent: usize) -> String {
        let node = self.node(id);
        let mut out = format!("{}({}", "  ".repeat(indent), node.ty.replace('_', "-"));
        for child in &node.children {
            match child {
                Child::Node(child) => {
                    out.push('\n');
                    out.push_str(&self.to_sexp_indented(*child, indent + 1));
                }
                Child::Nil => out.push_str(" nil"),
                Child::Sym(name) => {
                    out.push(' ');
                    out.push_str(&crate::ruby_inspect::symbol_inspect(name));
                }
                Child::Str(bytes) => {
                    out.push(' ');
                    out.push_str(&crate::ruby_inspect::string_inspect(bytes));
                }
                Child::Int(text) => {
                    out.push(' ');
                    out.push_str(text);
                }
                Child::Float(value) => {
                    out.push(' ');
                    out.push_str(&crate::ruby_format::float_to_s(*value));
                }
                Child::Rational(text) => {
                    out.push(' ');
                    out.push_str(&crate::ruby_inspect::rational_inspect(text));
                }
                Child::Complex(text) => {
                    out.push(' ');
                    out.push_str(&crate::ruby_inspect::complex_inspect(text));
                }
            }
        }
        out.push(')');
        out
    }
}

/// `String#strip` (Ruby 3.3): removes leading and trailing whitespace and
/// NUL bytes (`\0`, `\t`, `\n`, `\v`, `\f`, `\r`, space).
pub fn ruby_strip(bytes: &[u8]) -> &[u8] {
    let is_space = |byte: &u8| matches!(byte, 0 | b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    let start = bytes.iter().position(|byte| !is_space(byte)).unwrap_or(bytes.len());
    let rest = &bytes[start..];
    let end = rest.iter().rposition(|byte| !is_space(byte)).map_or(0, |index| index + 1);
    &rest[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_matches_ruby() {
        assert_eq!(ruby_strip(b"  a b \t\r\n"), b"a b");
        assert_eq!(ruby_strip(b"\0a\0"), b"a");
        assert_eq!(ruby_strip(b"   "), b"");
    }

    #[test]
    fn line_for_offsets() {
        let tree = Tree::new(b"a\nbc\n\nd".to_vec());
        assert_eq!(tree.line_for(0), 1);
        assert_eq!(tree.line_for(1), 1);
        assert_eq!(tree.line_for(2), 2);
        assert_eq!(tree.line_for(5), 3);
        assert_eq!(tree.line_for(6), 4);
        assert_eq!(tree.line_for(7), 4);
    }
}
