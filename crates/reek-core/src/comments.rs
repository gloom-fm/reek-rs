//! `Parser::Source::Comment.associate(ast, comments)` and Reek's dressing
//! of the tree with the result.
//!
//! `associate` keys its result by node with `eql?`, so structurally equal
//! nodes share one list: a comment above the first of two identical method
//! definitions is attached to both. `TreeDresser#dress` then looks up every
//! node of the tree, giving each node the comments of its equality class.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use crate::ast::{Child, NodeId, Range, Tree};
use crate::ruby_regexp::RubyRegexp;

/// Node types whose children `children_in_source_order` sorts by position.
const POSTFIX_TYPES: [&str; 6] = ["if", "while", "while_post", "until", "until_post", "masgn"];

/// `Associator::MAGIC_COMMENT_RE`.
const MAGIC_COMMENT_RE: &str = r"^#\s*(-\*-|)\s*(frozen_string_literal|warn_indent|warn_past_scope):.*\1$";

/// `Source::Buffer::ENCODING_RE`.
pub const ENCODING_RE: &str =
    r"[\s#](en)?coding\s*[:=]\s*((utf8-mac)|([A-Za-z0-9_-]+?)(-unix|-dos|-mac)|([A-Za-z0-9_-]+))";

/// Attaches the tree's comments to its nodes as Reek does.
pub fn associate(tree: &mut Tree) {
    let Some(root) = tree.root else { return };
    let hashes = parser_hashes(tree);
    let mut associator = Associator { tree, mapping: Mapping { hashes, buckets: HashMap::new() }, current: 0 };
    associator.advance_through_directives();
    associator.visit(root);
    let mapping = associator.mapping;
    let ids: Vec<NodeId> = (0..tree.nodes.len() as u32).map(NodeId).collect();
    for id in ids {
        if let Some(comments) = mapping.get(tree, id) {
            tree.nodes[id.0 as usize].comments = comments.to_vec();
        }
    }
}

/// Each node's `hash` as the parser gem's nodes have it: structural, but
/// hashing a `<<~` heredoc string's value from before dedenting
/// ([`crate::ast::NodeData::hashed_value`]). A node's children always come
/// before it in the tree.
fn parser_hashes(tree: &Tree) -> Vec<u64> {
    let mut hashes: Vec<u64> = Vec::with_capacity(tree.nodes.len());
    for node in &tree.nodes {
        let mut hasher = DefaultHasher::new();
        node.ty.hash(&mut hasher);
        for child in &node.children {
            match child {
                Child::Node(id) => hashes[id.0 as usize].hash(&mut hasher),
                Child::Str(value) => node.hashed_value.as_ref().unwrap_or(value).hash(&mut hasher),
                other => tree.child_hash(other).hash(&mut hasher),
            }
        }
        hashes.push(hasher.finish());
    }
    hashes
}

/// A `Hash` keyed by node: buckets by the parser gem's node hash, then
/// `eql?`.
struct Mapping {
    hashes: Vec<u64>,
    buckets: HashMap<u64, Vec<(NodeId, Vec<usize>)>>,
}

impl Mapping {
    fn push(&mut self, tree: &Tree, node: NodeId, comment: usize) {
        let bucket = self.buckets.entry(self.hashes[node.0 as usize]).or_default();
        match bucket.iter_mut().find(|(key, _)| tree.eql(*key, node)) {
            Some((_, comments)) => comments.push(comment),
            None => bucket.push((node, vec![comment])),
        }
    }

    fn get(&self, tree: &Tree, node: NodeId) -> Option<&[usize]> {
        let bucket = self.buckets.get(&self.hashes[node.0 as usize])?;
        bucket.iter().find(|(key, _)| tree.eql(*key, node)).map(|(_, comments)| comments.as_slice())
    }
}

struct Associator<'t> {
    tree: &'t mut Tree,
    mapping: Mapping,
    current: usize,
}

impl Associator<'_> {
    fn current_comment(&self) -> Option<(Range, usize)> {
        self.tree.comments.get(self.current).map(|comment| (comment.range, self.current))
    }

    fn advance_through_directives(&mut self) {
        if self.tree.comments.get(self.current).is_some_and(|c| c.text.starts_with(b"#!")) {
            self.current += 1;
        }
        let magic = RubyRegexp::new(MAGIC_COMMENT_RE, "").expect("magic comment regexp");
        if self.tree.comments.get(self.current).is_some_and(|c| magic.is_match(&c.text)) {
            self.current += 1;
        }
        let encoding = RubyRegexp::new(ENCODING_RE, "x").expect("encoding regexp");
        if self.tree.comments.get(self.current).is_some_and(|c| encoding.is_match(&c.text)) {
            self.current += 1;
        }
    }

    fn visit(&mut self, node: NodeId) {
        self.process_leading_comments(node);
        let Some((comment, _)) = self.current_comment() else { return };
        let comment_line = self.tree.line_for(comment.start);
        let heredoc = self.tree.loc(node).is_some_and(|loc| loc.heredoc);
        let last_line = self.tree.last_line(node).unwrap_or(0);
        if comment_line <= last_line || heredoc {
            for child in self.children_in_source_order(node) {
                self.visit(child);
            }
            self.process_trailing_comments(node);
        }
    }

    fn children_in_source_order(&self, node: NodeId) -> Vec<NodeId> {
        let mut children: Vec<NodeId> = if POSTFIX_TYPES.contains(&self.tree.ty(node)) {
            self.tree.child_nodes(node).collect()
        } else {
            self.tree.child_nodes(node).filter(|child| self.tree.expression(*child).is_some()).collect()
        };
        if POSTFIX_TYPES.contains(&self.tree.ty(node)) {
            children.sort_by_key(|child| self.tree.expression(*child).map_or(0, |range| range.start));
        }
        children
    }

    fn process_leading_comments(&mut self, node: NodeId) {
        if self.tree.ty(node) == "begin" {
            return;
        }
        while self.current_comment_before(node) {
            self.associate_and_advance(node);
        }
    }

    fn process_trailing_comments(&mut self, node: NodeId) {
        while self.current_comment_before_end(node) {
            self.associate_and_advance(node);
        }
        while self.current_comment_decorates(node) {
            self.associate_and_advance(node);
        }
    }

    fn current_comment_before(&self, node: NodeId) -> bool {
        match (self.current_comment(), self.tree.expression(node)) {
            (Some((comment, _)), Some(range)) => comment.end <= range.start,
            _ => false,
        }
    }

    fn current_comment_before_end(&self, node: NodeId) -> bool {
        match (self.current_comment(), self.tree.expression(node)) {
            (Some((comment, _)), Some(range)) => comment.end <= range.end,
            _ => false,
        }
    }

    fn current_comment_decorates(&self, node: NodeId) -> bool {
        match self.current_comment() {
            Some((comment, _)) => Some(self.tree.line_for(comment.start)) == self.tree.last_line(node),
            None => false,
        }
    }

    fn associate_and_advance(&mut self, node: NodeId) {
        let index = self.current;
        self.mapping.push(self.tree, node, index);
        self.current += 1;
    }
}
