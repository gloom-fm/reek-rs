//! Builds the `parser` gem's tree from Prism's tree.
//!
//! This ports `Prism::Translation::Parser::Compiler` (prism 2.1.0,
//! `translation/parser/compiler.rb`) together with the parts of
//! `Parser::Builders::Default` (parser 3.3.14.0) it calls, configured as
//! Reek's `Reek::AST::Builder` is: `emit_lambda` on and every other `emit_*`
//! flag off, so calls to `[]` stay `send`, `...` parameters become
//! `forward_args`, keyword arguments stay `hash`, `__ENCODING__` becomes
//! `(const (const nil :Encoding) :UTF_8)` and block parameters never become
//! `procarg0`. `__FILE__` and `__LINE__` become literals.
//!
//! Compiler methods are named `visit_*` after the methods they port; builder
//! methods are named `b_*` after `Parser::Builders::Default` methods.

use ruby_prism::{Location, Node};

use crate::ast::{Child, Loc, NodeId, Range, Tree};

/// The compiler's `forwarding`, `in_destructure` and `in_pattern` state
/// (`copy_compiler`).
#[derive(Clone, Copy, Debug, Default)]
struct Scope {
    forward_rest: bool,
    forward_kwrest: bool,
    forward_block: bool,
    forward_all: bool,
    in_destructure: bool,
    in_pattern: bool,
}

impl Scope {
    fn without_forwarding(self) -> Self {
        Scope { forward_rest: false, forward_kwrest: false, forward_block: false, forward_all: false, ..self }
    }

    fn destructure(self) -> Self {
        Scope { in_destructure: true, ..self }
    }

    fn pattern(self, in_pattern: bool) -> Self {
        Scope { in_pattern, ..self }
    }
}

/// A token: its text and range (`[value, range]` in the builder).
#[derive(Clone, Copy, Debug)]
struct Tok<'a> {
    text: &'a [u8],
    range: Range,
}

/// A part of a string for `visit_heredoc`: a `StringNode` (real or made by
/// `StringNode#to_interpolated`) or any other node.
enum Part<'pr> {
    Str { unescaped: Vec<u8>, content: Range, location: Range },
    Node(Node<'pr>),
}

/// Translates a Prism program. `file_name` is the buffer name `__FILE__`
/// becomes. Returns `None` for a program without statements.
pub fn translate(tree: &mut Tree, program: &Node<'_>, file_name: &[u8]) -> Option<NodeId> {
    let mut translator = Translator { tree, file_name: file_name.to_vec(), sign_fold: None };
    translator.visit_node(program, Scope::default())
}

struct Translator<'t> {
    tree: &'t mut Tree,
    file_name: Vec<u8>,
    /// A unary `-` or `+` separated from a numeric literal by whitespace,
    /// waiting for that literal to be built (see [`SignFold`]).
    sign_fold: Option<SignFold>,
}

/// The parser gem's lexer reads `-`, whitespace and a number as
/// `tUMINUS_NUM` and folds the sign into the literal (`- 1.abs` is
/// `(-1).abs`); Prism reads it as a unary operator call on the whole operand
/// (`-(1.abs)`). The literal starting at `literal_start` takes the sign and
/// begins at `operator`.
#[derive(Clone, Copy, Debug)]
struct SignFold {
    literal_start: u32,
    operator: Range,
    negative: bool,
}

fn range(location: &Location<'_>) -> Range {
    Range::new(location.start(), location.end())
}

fn lines(bytes: &[u8]) -> Vec<&[u8]> {
    // String#lines: split after each "\n".
    let mut out = Vec::new();
    let mut start = 0;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            out.push(&bytes[start..=index]);
            start = index + 1;
        }
    }
    if start < bytes.len() {
        out.push(&bytes[start..]);
    }
    out
}

fn starts_with_any(text: Option<&[u8]>, prefixes: &[&[u8]]) -> bool {
    text.is_some_and(|text| prefixes.iter().any(|prefix| text.starts_with(prefix)))
}

/// `Integer#to_s` for a Prism integer (sign and base-2^32 digits).
pub fn integer_text(negative: bool, digits: &[u32]) -> String {
    let mut limbs: Vec<u32> = digits.to_vec();
    while limbs.last() == Some(&0) {
        limbs.pop();
    }
    if limbs.is_empty() {
        return "0".to_string();
    }
    let mut chunks = Vec::new();
    while !limbs.is_empty() {
        let mut remainder: u64 = 0;
        for limb in limbs.iter_mut().rev() {
            let current = (remainder << 32) | u64::from(*limb);
            *limb = (current / 1_000_000_000) as u32;
            remainder = current % 1_000_000_000;
        }
        chunks.push(remainder as u32);
        while limbs.last() == Some(&0) {
            limbs.pop();
        }
    }
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    out.push_str(&chunks.last().unwrap().to_string());
    for chunk in chunks.iter().rev().skip(1) {
        out.push_str(&format!("{chunk:09}"));
    }
    out
}

fn integer_child(value: ruby_prism::Integer<'_>) -> (bool, Vec<u32>) {
    let (negative, digits) = value.to_u32_digits();
    (negative, digits.to_vec())
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn digits_to_u128(digits: &[u32]) -> Option<u128> {
    let mut value: u128 = 0;
    for (index, digit) in digits.iter().enumerate() {
        if *digit == 0 {
            continue;
        }
        if index >= 4 {
            return None;
        }
        value |= u128::from(*digit) << (32 * index);
    }
    Some(value)
}

/// `Rational(numerator, denominator).to_s`, reduced when it fits in 128 bits.
fn rational_text(numerator: (bool, Vec<u32>), denominator: (bool, Vec<u32>)) -> String {
    let negative = numerator.0 != denominator.0;
    match (digits_to_u128(&numerator.1), digits_to_u128(&denominator.1)) {
        (Some(n), Some(d)) if d != 0 => {
            let g = gcd_u128(n, d).max(1);
            let sign = if negative && n != 0 { "-" } else { "" };
            format!("{sign}{}/{}", n / g, d / g)
        }
        _ => format!(
            "{}/{}",
            integer_text(negative, &numerator.1),
            integer_text(false, &denominator.1)
        ),
    }
}

/// `Complex(0, imaginary).to_s` given `imaginary.to_s` and its sign.
fn complex_text(imaginary: &str) -> String {
    match imaginary.strip_prefix('-') {
        Some(magnitude) => format!("0-{magnitude}i"),
        None => format!("0+{imaginary}i"),
    }
}

impl<'t> Translator<'t> {
    // =====================================================================
    // Tokens and ranges

    fn tok<'a>(&'a self, location: Option<Location<'_>>) -> Option<Tok<'a>> {
        location.map(|location| {
            let range = range(&location);
            Tok { text: &self.tree.source[range.start as usize..range.end as usize], range }
        })
    }

    fn text(&self, range: Range) -> &[u8] {
        &self.tree.source[range.start as usize..range.end as usize]
    }

    fn tok_at(&self, range: Range) -> Tok<'_> {
        Tok { text: self.text(range), range }
    }

    /// `srange_semicolon`: the `;` right after `start` (after whitespace),
    /// used as a `then` token.
    fn srange_semicolon(&self, start: u32, end: Option<u32>) -> Option<Range> {
        let end = end?;
        if end < start {
            return None;
        }
        let bytes = &self.tree.source[start as usize..end as usize];
        // The parser gem's `then` is the first terminator: a `;` after a
        // newline belongs to the (empty) statements instead.
        let spaces = bytes.iter().take_while(|byte| matches!(byte, b' ' | b'\t' | 0x0b | 0x0c | b'\r')).count();
        if bytes.get(spaces) == Some(&b';') {
            let finish = start + spaces as u32 + 1;
            Some(Range::new(finish - 1, finish))
        } else {
            None
        }
    }

    fn owned_tok(&self, location: Option<Location<'_>>) -> Option<(Vec<u8>, Range)> {
        self.tok(location).map(|tok| (tok.text.to_vec(), tok.range))
    }

    // =====================================================================
    // Node helpers

    fn n(&mut self, ty: &'static str, children: Vec<Child>, loc: Loc) -> NodeId {
        self.tree.add(ty, children, Some(loc))
    }

    fn ty(&self, id: NodeId) -> &'static str {
        self.tree.ty(id)
    }

    fn expr(&self, id: NodeId) -> Option<Range> {
        self.tree.expression(id)
    }

    fn join_opt(a: Option<Range>, b: Option<Range>) -> Option<Range> {
        match (a, b) {
            (Some(a), Some(b)) => Some(a.join(b)),
            (a, b) => a.or(b),
        }
    }

    fn join_exprs(&self, left: NodeId, right: NodeId) -> Option<Range> {
        Self::join_opt(self.expr(left), self.expr(right))
    }

    fn nodes(ids: &[NodeId]) -> Vec<Child> {
        ids.iter().map(|id| Child::Node(*id)).collect()
    }

    fn opt(id: Option<NodeId>) -> Child {
        id.map_or(Child::Nil, Child::Node)
    }

    fn loc_begin(&self, id: NodeId) -> Option<Range> {
        self.tree.loc(id).and_then(|loc| loc.begin)
    }

    fn loc_end(&self, id: NodeId) -> Option<Range> {
        self.tree.loc(id).and_then(|loc| loc.end)
    }

    fn str_value(&self, id: NodeId) -> Option<&[u8]> {
        match self.tree.children(id).first() {
            Some(Child::Str(bytes)) => Some(bytes),
            _ => None,
        }
    }

    // =====================================================================
    // Source maps (Parser::Builders::Default private methods)

    fn collection_map(&self, begin: Option<Range>, parts: &[NodeId], end: Option<Range>) -> Loc {
        let expression = match (begin, end) {
            (Some(begin), Some(end)) => Some(begin.join(end)),
            _ => match (parts.first(), parts.last()) {
                (Some(first), Some(last)) => self.join_exprs(*first, *last),
                _ => begin.or(end),
            },
        };
        Loc { expression, begin, end, heredoc: false }
    }

    fn string_map(&self, begin: Option<Tok<'_>>, parts: &[NodeId], end: Option<Range>) -> Loc {
        if let Some(begin) = begin {
            if begin.text.starts_with(b"<<") {
                return Loc { expression: Some(begin.range), begin: None, end: None, heredoc: true };
            }
        }
        self.collection_map(begin.map(|t| t.range), parts, end)
    }

    fn keyword_map(&self, keyword: Range, args: &[Option<NodeId>], end: Option<Range>) -> Loc {
        let end_l = if end.is_some() {
            end
        } else if args.iter().any(Option::is_some) && args.last().unwrap().is_some() {
            self.expr(args.last().unwrap().unwrap())
        } else if args.iter().any(Option::is_some) && args.len() > 1 {
            args[args.len() - 2].and_then(|id| self.expr(id))
        } else {
            Some(keyword)
        };
        Loc::expr(Self::join_opt(Some(keyword), end_l))
    }

    fn send_map(
        &self,
        receiver: Option<NodeId>,
        selector: Option<Range>,
        rparen: Option<Range>,
        args: &[NodeId],
    ) -> Loc {
        let begin_l = match receiver {
            Some(receiver) => self.expr(receiver),
            None => selector,
        };
        let end_l = if rparen.is_some() {
            rparen
        } else if let Some(last) = args.last() {
            self.expr(*last)
        } else {
            selector
        };
        Loc::expr(Self::join_opt(begin_l, end_l))
    }

    fn unary_op_map(&self, op: Range, arg: Option<NodeId>) -> Loc {
        Loc::expr(match arg {
            Some(arg) => Self::join_opt(Some(op), self.expr(arg)),
            None => Some(op),
        })
    }

    fn binary_op_map(&self, left: NodeId, right: NodeId) -> Loc {
        Loc::expr(self.join_exprs(left, right))
    }

    fn token_map(range: Range) -> Loc {
        Loc::expr(Some(range))
    }

    // =====================================================================
    // Builder methods

    fn b_string_internal(&mut self, value: Vec<u8>, range: Range) -> NodeId {
        self.n("str", vec![Child::Str(value.into())], Loc::expr(Some(range)))
    }

    fn collapse_string_parts(&self, parts: &[NodeId]) -> bool {
        parts.len() == 1 && matches!(self.ty(parts[0]), "str" | "dstr")
    }

    fn b_string_compose(&mut self, begin: Option<Tok<'_>>, parts: Vec<NodeId>, end: Option<Range>) -> NodeId {
        if self.collapse_string_parts(&parts) {
            if begin.is_none() && end.is_none() {
                parts[0]
            } else {
                let children = self.tree.children(parts[0]).to_vec();
                let loc = self.string_map(begin, &parts, end);
                self.n("str", children, loc)
            }
        } else {
            let loc = self.string_map(begin, &parts, end);
            self.n("dstr", Self::nodes(&parts), loc)
        }
    }

    fn b_symbol_compose(&mut self, begin: Option<Range>, parts: Vec<NodeId>, end: Option<Range>) -> NodeId {
        if self.collapse_string_parts(&parts) {
            let value = self.str_value(parts[0]).unwrap_or_default().to_vec();
            let expression = match (begin, end) {
                (Some(begin), Some(end)) => Some(begin.join(end)),
                _ => self.expr(parts[0]),
            };
            self.n("sym", vec![Child::Sym(value.into())], Loc { expression, begin, end, heredoc: false })
        } else {
            let loc = self.collection_map(begin, &parts, end);
            self.n("dsym", Self::nodes(&parts), loc)
        }
    }

    fn b_xstring_compose(&mut self, begin: Option<Tok<'_>>, parts: Vec<NodeId>, end: Option<Range>) -> NodeId {
        let loc = self.string_map(begin, &parts, end);
        self.n("xstr", Self::nodes(&parts), loc)
    }

    fn b_regexp_compose(&mut self, begin: Range, mut parts: Vec<NodeId>, end: Range, options: NodeId) -> NodeId {
        let expression = Self::join_opt(Some(begin), self.expr(options));
        parts.push(options);
        self.n("regexp", Self::nodes(&parts), Loc { expression, begin: Some(begin), end: Some(end), heredoc: false })
    }

    fn b_regexp_options(&mut self, text: &[u8], range: Range) -> NodeId {
        let mut options: Vec<u8> = text.to_vec();
        options.sort_unstable();
        options.dedup();
        let children = options.iter().map(|byte| Child::Sym(vec![*byte].into())).collect();
        self.n("regopt", children, Self::token_map(range))
    }

    fn b_array(&mut self, begin: Option<Range>, elements: Vec<NodeId>, end: Option<Range>) -> NodeId {
        let loc = self.collection_map(begin, &elements, end);
        self.n("array", Self::nodes(&elements), loc)
    }

    fn b_splat(&mut self, star: Range, arg: Option<NodeId>) -> NodeId {
        let loc = self.unary_op_map(star, arg);
        let children = arg.map(|arg| vec![Child::Node(arg)]).unwrap_or_default();
        self.n("splat", children, loc)
    }

    fn b_pair(&mut self, key: NodeId, value: NodeId) -> NodeId {
        let loc = self.binary_op_map(key, value);
        self.n("pair", vec![Child::Node(key), Child::Node(value)], loc)
    }

    fn b_pair_keyword(&mut self, key: &[u8], key_range: Range, value: NodeId) -> NodeId {
        let key_l = Range::new(key_range.start, key_range.end - 1);
        let key_node = self.n("sym", vec![Child::sym_name(key)], Loc::expr(Some(key_l)));
        let expression = Self::join_opt(Some(key_range), self.expr(value));
        self.n("pair", vec![Child::Node(key_node), Child::Node(value)], Loc::expr(expression))
    }

    fn b_pair_quoted(&mut self, begin: Range, parts: Vec<NodeId>, end: Range, value: NodeId) -> NodeId {
        let quote_l = Range::new(end.end - 2, end.end - 1);
        let key = self.b_symbol_compose(Some(begin), parts, Some(quote_l));
        let expression = Self::join_opt(Some(begin), self.expr(value));
        self.n("pair", vec![Child::Node(key), Child::Node(value)], Loc::expr(expression))
    }

    fn b_kwsplat(&mut self, dstar: Range, arg: NodeId) -> NodeId {
        let loc = self.unary_op_map(dstar, Some(arg));
        self.n("kwsplat", vec![Child::Node(arg)], loc)
    }

    fn b_associate(&mut self, begin: Option<Range>, pairs: Vec<NodeId>, end: Option<Range>) -> NodeId {
        let loc = self.collection_map(begin, &pairs, end);
        self.n("hash", Self::nodes(&pairs), loc)
    }

    fn b_range(&mut self, ty: &'static str, left: Option<NodeId>, op: Range, right: Option<NodeId>) -> NodeId {
        let expression = match (left, right) {
            (Some(left), Some(right)) => self.join_exprs(left, right),
            (Some(left), None) => Self::join_opt(self.expr(left), Some(op)),
            (None, Some(right)) => Self::join_opt(Some(op), self.expr(right)),
            (None, None) => None,
        };
        self.n(ty, vec![Self::opt(left), Self::opt(right)], Loc::expr(expression))
    }

    fn b_leaf(&mut self, ty: &'static str, range: Range) -> NodeId {
        self.n(ty, Vec::new(), Self::token_map(range))
    }

    fn b_named(&mut self, ty: &'static str, name: &[u8], range: Range) -> NodeId {
        self.n(ty, vec![Child::sym_name(name)], Self::token_map(range))
    }

    fn b_const(&mut self, name: &[u8], range: Range) -> NodeId {
        self.n("const", vec![Child::Nil, Child::sym_name(name)], Self::token_map(range))
    }

    fn b_const_global(&mut self, colon3: Range, name: &[u8], name_range: Range) -> NodeId {
        let cbase = self.b_leaf("cbase", colon3);
        let expression = Some(colon3.join(name_range));
        self.n("const", vec![Child::Node(cbase), Child::sym_name(name)], Loc::expr(expression))
    }

    fn b_const_fetch(&mut self, scope: NodeId, name: &[u8], name_range: Range) -> NodeId {
        let expression = Self::join_opt(self.expr(scope), Some(name_range));
        self.n("const", vec![Child::Node(scope), Child::sym_name(name)], Loc::expr(expression))
    }

    /// `assignable`: the write form of a variable or constant node.
    fn b_assignable(&mut self, node: NodeId) -> NodeId {
        let ty = match self.ty(node) {
            "cvar" => "cvasgn",
            "ivar" => "ivasgn",
            "gvar" => "gvasgn",
            "const" => "casgn",
            "ident" => "lvasgn",
            _ => return node,
        };
        self.tree.updated(node, Some(ty), None, None)
    }

    fn b_assign(&mut self, lhs: NodeId, rhs: Option<NodeId>) -> NodeId {
        let mut children = self.tree.children(lhs).to_vec();
        children.push(Self::opt(rhs));
        let expression = match rhs {
            Some(rhs) => self.join_exprs(lhs, rhs),
            None => self.expr(lhs),
        };
        let loc = Loc::expr(expression);
        self.tree.updated(lhs, None, Some(children), Some(Some(loc)))
    }

    fn b_op_assign(&mut self, lhs: NodeId, operator: &[u8], rhs: NodeId) -> NodeId {
        let expression = self.join_exprs(lhs, rhs);
        let loc = Loc::expr(expression);
        match operator {
            b"&&" => self.n("and_asgn", vec![Child::Node(lhs), Child::Node(rhs)], loc),
            b"||" => self.n("or_asgn", vec![Child::Node(lhs), Child::Node(rhs)], loc),
            _ => self.n("op_asgn", vec![Child::Node(lhs), Child::sym_name(operator), Child::Node(rhs)], loc),
        }
    }

    fn b_multi_lhs(&mut self, begin: Option<Range>, items: Vec<NodeId>, end: Option<Range>) -> NodeId {
        let loc = self.collection_map(begin, &items, end);
        self.n("mlhs", Self::nodes(&items), loc)
    }

    fn b_args(&mut self, begin: Option<Range>, args: Vec<NodeId>, end: Option<Range>) -> NodeId {
        let loc = self.collection_map(begin, &args, end);
        if args.len() == 1 && self.ty(args[0]) == "forward_arg" {
            self.n("forward_args", Vec::new(), loc)
        } else {
            self.n("args", Self::nodes(&args), loc)
        }
    }

    fn b_arg_prefix(&mut self, ty: &'static str, op: Range, name: Option<(&[u8], Range)>) -> NodeId {
        match name {
            Some((name, name_range)) => self.n(ty, vec![Child::sym_name(name)], Loc::expr(Some(op.join(name_range)))),
            None => self.n(ty, Vec::new(), Loc::expr(Some(op))),
        }
    }

    fn b_call_method(
        &mut self,
        receiver: Option<NodeId>,
        dot: Option<&[u8]>,
        selector: Option<(&[u8], Range)>,
        lparen: Option<Range>,
        args: Vec<NodeId>,
        rparen: Option<Range>,
    ) -> NodeId {
        let ty = if dot == Some(b"&.") { "csend" } else { "send" };
        let name: &[u8] = selector.map_or(b"call", |(name, _)| name);
        let loc = self.send_map(receiver, selector.map(|(_, r)| r), rparen, &args);
        let _ = lparen;
        let mut children = vec![Self::opt(receiver), Child::sym_name(name)];
        children.extend(args.iter().map(|id| Child::Node(*id)));
        self.n(ty, children, loc)
    }

    fn b_block(&mut self, call: NodeId, begin: Range, args: Child, body: Option<NodeId>, end: Range) -> NodeId {
        let numbered = matches!(args, Child::Int(_));
        let ty = if numbered { "numblock" } else { "block" };
        if matches!(self.ty(call), "send" | "csend" | "index" | "super" | "zsuper" | "lambda") {
            let expression = Self::join_opt(self.expr(call), Some(end));
            self.n(ty, vec![Child::Node(call), args, Self::opt(body)], Loc { expression, begin: Some(begin), end: Some(end), heredoc: false })
        } else {
            let actual = self.tree.child_node(call, 0).expect("block on a wrapped call");
            let expression = Self::join_opt(self.expr(actual), Some(end));
            let block = self.n(ty, vec![Child::Node(actual), args, Self::opt(body)], Loc { expression, begin: Some(begin), end: Some(end), heredoc: false });
            let outer = self.join_exprs(call, block);
            let call_ty = self.ty(call);
            self.n(call_ty, vec![Child::Node(block)], Loc::expr(outer))
        }
    }

    fn b_block_pass(&mut self, amper: Range, arg: Option<NodeId>) -> NodeId {
        let loc = self.unary_op_map(amper, arg);
        self.n("block_pass", vec![Self::opt(arg)], loc)
    }

    fn b_attr_asgn(&mut self, receiver: Option<NodeId>, dot: Option<&[u8]>, selector: (&[u8], Range)) -> NodeId {
        let mut name = selector.0.to_vec();
        name.push(b'=');
        let ty = if dot == Some(b"&.") { "csend" } else { "send" };
        let loc = self.send_map(receiver, Some(selector.1), None, &[]);
        self.n(ty, vec![Self::opt(receiver), Child::Sym(name.into())], loc)
    }

    fn b_index(&mut self, ty_name: &[u8], receiver: Option<NodeId>, indexes: Vec<NodeId>, rbrack: Option<Range>) -> NodeId {
        let expression = Self::join_opt(receiver.and_then(|r| self.expr(r)), rbrack);
        let mut children = vec![Self::opt(receiver), Child::sym_name(ty_name)];
        children.extend(indexes.iter().map(|id| Child::Node(*id)));
        self.n("send", children, Loc::expr(expression))
    }

    fn b_match_op(&mut self, receiver: NodeId, arg: NodeId) -> NodeId {
        let loc = self.binary_op_map(receiver, arg);
        if self.static_regexp_node(receiver) {
            self.n("match_with_lvasgn", vec![Child::Node(receiver), Child::Node(arg)], loc)
        } else {
            self.n("send", vec![Child::Node(receiver), Child::sym_name(b"=~"), Child::Node(arg)], loc)
        }
    }

    /// `static_regexp_node(node)` is truthy: a regexp whose parts are all
    /// plain strings (version 33).
    fn static_regexp_node(&self, node: NodeId) -> bool {
        if self.ty(node) != "regexp" {
            return false;
        }
        let children = self.tree.children(node);
        children[..children.len() - 1].iter().all(|child| child.node().is_some_and(|id| self.ty(id) == "str"))
    }

    fn b_not_op(&mut self, not: Range, begin: Option<Range>, receiver: Option<NodeId>, end: Option<Range>) -> NodeId {
        match receiver {
            None => {
                let nil_loc = self.collection_map(begin, &[], end);
                let nil_node = self.n("begin", Vec::new(), nil_loc);
                let loc = self.unary_op_map(not, Some(nil_node));
                self.n("send", vec![Child::Node(nil_node), Child::sym_name(b"!")], loc)
            }
            Some(receiver) => {
                let condition = self.check_condition(receiver);
                let loc = self.send_map(None, Some(not), end, &[receiver]);
                self.n("send", vec![Child::Node(condition), Child::sym_name(b"!")], loc)
            }
        }
    }

    fn b_logical_op(&mut self, ty: &'static str, left: NodeId, right: NodeId) -> NodeId {
        let loc = self.binary_op_map(left, right);
        self.n(ty, vec![Child::Node(left), Child::Node(right)], loc)
    }

    #[allow(clippy::too_many_arguments)]
    fn b_condition(
        &mut self,
        keyword: Range,
        cond: NodeId,
        then: Option<Range>,
        if_true: Option<NodeId>,
        else_t: Option<Range>,
        if_false: Option<NodeId>,
        end: Option<Range>,
    ) -> NodeId {
        let condition = self.check_condition(cond);
        let loc = self.condition_map(keyword, cond, then, if_true, else_t, if_false, end);
        self.n("if", vec![Child::Node(condition), Self::opt(if_true), Self::opt(if_false)], loc)
    }

    #[allow(clippy::too_many_arguments)]
    fn condition_map(
        &self,
        keyword: Range,
        cond: NodeId,
        begin: Option<Range>,
        body: Option<NodeId>,
        else_t: Option<Range>,
        else_e: Option<NodeId>,
        end: Option<Range>,
    ) -> Loc {
        let else_expr = else_e.and_then(|id| self.expr(id));
        let body_expr = body.and_then(|id| self.expr(id));
        let end_l = if end.is_some() {
            end
        } else if else_expr.is_some() {
            else_expr
        } else if else_t.is_some() {
            else_t
        } else if body_expr.is_some() {
            body_expr
        } else if begin.is_some() {
            begin
        } else {
            self.expr(cond)
        };
        Loc::expr(Self::join_opt(Some(keyword), end_l))
    }

    fn b_condition_mod(&mut self, if_true: Option<NodeId>, if_false: Option<NodeId>, cond: NodeId) -> NodeId {
        let condition = self.check_condition(cond);
        let pre = if_true.or(if_false).expect("modifier body");
        let loc = Loc::expr(self.join_exprs(pre, cond));
        self.n("if", vec![Child::Node(condition), Self::opt(if_true), Self::opt(if_false)], loc)
    }

    fn b_ternary(&mut self, cond: NodeId, if_true: Option<NodeId>, if_false: Option<NodeId>) -> NodeId {
        let condition = self.check_condition(cond);
        let expression = Self::join_opt(self.expr(cond), if_false.and_then(|id| self.expr(id)));
        self.n("if", vec![Child::Node(condition), Self::opt(if_true), Self::opt(if_false)], Loc::expr(expression))
    }

    /// `check_condition`: conditions become flip-flops and
    /// `match_current_line` where Ruby treats them so.
    fn check_condition(&mut self, cond: NodeId) -> NodeId {
        match self.ty(cond) {
            "begin" => {
                if self.tree.children(cond).len() == 1 {
                    let child = self.tree.child_node(cond, 0).unwrap();
                    let checked = self.check_condition(child);
                    self.tree.updated(cond, None, Some(vec![Child::Node(checked)]), None)
                } else {
                    cond
                }
            }
            "and" | "or" => {
                let left = self.tree.child_node(cond, 0).unwrap();
                let right = self.tree.child_node(cond, 1).unwrap();
                let left = self.check_condition(left);
                let right = self.check_condition(right);
                self.tree.updated(cond, None, Some(vec![Child::Node(left), Child::Node(right)]), None)
            }
            ty @ ("irange" | "erange") => {
                let flip = if ty == "irange" { "iflipflop" } else { "eflipflop" };
                let left = self.tree.child_node(cond, 0);
                let right = self.tree.child_node(cond, 1);
                let left = left.map(|id| self.check_condition(id));
                let right = right.map(|id| self.check_condition(id));
                self.tree.updated(cond, Some(flip), Some(vec![Self::opt(left), Self::opt(right)]), None)
            }
            "regexp" => {
                let expression = self.expr(cond);
                self.n("match_current_line", vec![Child::Node(cond)], Loc::expr(expression))
            }
            _ => cond,
        }
    }

    fn b_when(&mut self, keyword: Range, patterns: Vec<NodeId>, body: Option<NodeId>) -> NodeId {
        let mut args: Vec<Option<NodeId>> = patterns.iter().map(|id| Some(*id)).collect();
        args.push(body);
        let loc = self.keyword_map(keyword, &args, None);
        let children = args.iter().map(|id| Self::opt(*id)).collect();
        self.n("when", children, loc)
    }

    #[allow(clippy::too_many_arguments)]
    fn b_case(
        &mut self,
        ty: &'static str,
        keyword: Range,
        expr: Option<NodeId>,
        bodies: Vec<NodeId>,
        else_t: Option<Range>,
        else_body: Option<NodeId>,
        end: Range,
    ) -> NodeId {
        let expression = Some(keyword.join(end));
        let mut children = vec![Self::opt(expr)];
        children.extend(bodies.iter().map(|id| Child::Node(*id)));
        let else_body = match else_t {
            Some(else_t) if ty == "case_match" && else_body.is_none() => {
                Some(self.n("empty_else", Vec::new(), Self::token_map(else_t)))
            }
            _ => else_body,
        };
        children.push(Self::opt(else_body));
        self.n(ty, children, Loc::expr(expression))
    }

    fn b_loop(&mut self, ty: &'static str, keyword: Range, cond: NodeId, body: Option<NodeId>, end: Range) -> NodeId {
        let condition = self.check_condition(cond);
        self.n(ty, vec![Child::Node(condition), Self::opt(body)], Loc::expr(Some(keyword.join(end))))
    }

    fn b_loop_mod(&mut self, ty: &'static str, body: NodeId, cond: NodeId) -> NodeId {
        let ty = if self.ty(body) == "kwbegin" {
            if ty == "while" {
                "while_post"
            } else {
                "until_post"
            }
        } else {
            ty
        };
        let condition = self.check_condition(cond);
        let loc = Loc::expr(self.join_exprs(body, cond));
        self.n(ty, vec![Child::Node(condition), Child::Node(body)], loc)
    }

    fn b_keyword_cmd(
        &mut self,
        ty: &'static str,
        keyword: Range,
        args: Vec<NodeId>,
        rparen: Option<Range>,
    ) -> NodeId {
        let optional: Vec<Option<NodeId>> = args.iter().map(|id| Some(*id)).collect();
        let loc = self.keyword_map(keyword, &optional, rparen);
        self.n(ty, Self::nodes(&args), loc)
    }

    fn b_rescue_body(
        &mut self,
        keyword: Range,
        exc_list: Option<NodeId>,
        exc_var: Option<NodeId>,
        then: Option<Range>,
        body: Option<NodeId>,
    ) -> NodeId {
        let end_l = body
            .and_then(|id| self.expr(id))
            .or(then)
            .or_else(|| exc_var.and_then(|id| self.expr(id)))
            .or_else(|| exc_list.and_then(|id| self.expr(id)))
            .unwrap_or(keyword);
        let children = vec![Self::opt(exc_list), Self::opt(exc_var), Self::opt(body)];
        self.n("resbody", children, Loc::expr(Some(keyword.join(end_l))))
    }

    fn b_begin_body(
        &mut self,
        compound: Option<NodeId>,
        rescue_bodies: Vec<NodeId>,
        else_t: Option<Range>,
        else_body: Option<NodeId>,
        ensure_t: Option<Range>,
        ensure_body: Option<NodeId>,
    ) -> Option<NodeId> {
        let mut compound = compound;
        if !rescue_bodies.is_empty() {
            let begin_l = compound.and_then(|id| self.expr(id)).or_else(|| self.expr(rescue_bodies[0]));
            let end_l = if let Some(else_t) = else_t {
                else_body.and_then(|id| self.expr(id)).or(Some(else_t))
            } else {
                self.expr(*rescue_bodies.last().unwrap())
            };
            let mut children = vec![Self::opt(compound)];
            children.extend(rescue_bodies.iter().map(|id| Child::Node(*id)));
            children.push(if else_t.is_some() { Self::opt(else_body) } else { Child::Nil });
            compound = Some(self.n("rescue", children, Loc::expr(Self::join_opt(begin_l, end_l))));
        } else if let Some(else_t) = else_t {
            let mut statements = Vec::new();
            if let Some(stmt) = compound {
                if self.ty(stmt) == "begin" {
                    statements.extend(self.tree.child_nodes(stmt));
                } else {
                    statements.push(stmt);
                }
            }
            let else_loc = self.collection_map(Some(else_t), &else_body.into_iter().collect::<Vec<_>>(), None);
            let else_node = self.n("begin", vec![Self::opt(else_body)], else_loc);
            statements.push(else_node);
            let loc = self.collection_map(None, &statements, None);
            compound = Some(self.n("begin", Self::nodes(&statements), loc));
        }
        if let Some(ensure_t) = ensure_t {
            let begin_l = match compound {
                Some(id) => self.expr(id),
                None => Some(ensure_t),
            };
            let end_l = match ensure_body {
                Some(id) => self.expr(id),
                None => Some(ensure_t),
            };
            compound = Some(self.n(
                "ensure",
                vec![Self::opt(compound), Self::opt(ensure_body)],
                Loc::expr(Self::join_opt(begin_l, end_l)),
            ));
        }
        compound
    }

    fn b_compstmt(&mut self, statements: Vec<NodeId>) -> Option<NodeId> {
        match statements.len() {
            0 => None,
            1 => Some(statements[0]),
            _ => {
                let loc = self.collection_map(None, &statements, None);
                Some(self.n("begin", Self::nodes(&statements), loc))
            }
        }
    }

    fn b_begin(&mut self, begin: Option<Range>, body: Option<NodeId>, end: Option<Range>) -> NodeId {
        match body {
            None => {
                let loc = self.collection_map(begin, &[], end);
                self.n("begin", Vec::new(), loc)
            }
            Some(body)
                if self.ty(body) == "mlhs"
                    || (self.ty(body) == "begin" && self.loc_begin(body).is_none() && self.loc_end(body).is_none()) =>
            {
                let children: Vec<NodeId> = self.tree.child_nodes(body).collect();
                let all = self.tree.children(body).to_vec();
                let loc = self.collection_map(begin, &children, end);
                let ty = self.ty(body);
                self.n(ty, all, loc)
            }
            Some(body) => {
                let loc = self.collection_map(begin, &[body], end);
                self.n("begin", vec![Child::Node(body)], loc)
            }
        }
    }

    fn b_begin_keyword(&mut self, begin: Range, body: Option<NodeId>, end: Option<Range>) -> NodeId {
        match body {
            None => {
                let loc = self.collection_map(Some(begin), &[], end);
                self.n("kwbegin", Vec::new(), loc)
            }
            Some(body) if self.ty(body) == "begin" && self.loc_begin(body).is_none() && self.loc_end(body).is_none() => {
                let children: Vec<NodeId> = self.tree.child_nodes(body).collect();
                let all = self.tree.children(body).to_vec();
                let loc = self.collection_map(Some(begin), &children, end);
                self.n("kwbegin", all, loc)
            }
            Some(body) => {
                let loc = self.collection_map(Some(begin), &[body], end);
                self.n("kwbegin", vec![Child::Node(body)], loc)
            }
        }
    }

    fn b_binary(&mut self, ty: &'static str, left: NodeId, right: NodeId) -> NodeId {
        let loc = self.binary_op_map(left, right);
        self.n(ty, vec![Child::Node(left), Child::Node(right)], loc)
    }

    fn b_match_var(&mut self, name: &[u8], range: Range) -> NodeId {
        self.n("match_var", vec![Child::sym_name(name)], Loc::expr(Some(range)))
    }

    fn b_match_rest(&mut self, star: Range, name: Option<(&[u8], Range)>) -> NodeId {
        match name {
            None => self.n("match_rest", Vec::new(), Loc::expr(Some(star))),
            Some((name, range)) => {
                let var = self.b_match_var(name, range);
                let loc = self.unary_op_map(star, Some(var));
                self.n("match_rest", vec![Child::Node(var)], loc)
            }
        }
    }

    fn b_pattern_collection(&mut self, ty: &'static str, begin: Option<Range>, elements: Vec<NodeId>, end: Option<Range>) -> NodeId {
        let loc = self.collection_map(begin, &elements, end);
        self.n(ty, Self::nodes(&elements), loc)
    }

    fn b_array_pattern(&mut self, begin: Option<Range>, elements: Vec<NodeId>, end: Option<Range>) -> NodeId {
        let mut trailing_comma = false;
        let node_elements: Vec<NodeId> = elements
            .iter()
            .map(|element| {
                if self.ty(*element) == "match_with_trailing_comma" {
                    trailing_comma = true;
                    self.tree.child_node(*element, 0).unwrap()
                } else {
                    trailing_comma = false;
                    *element
                }
            })
            .collect();
        let ty = if trailing_comma { "array_pattern_with_tail" } else { "array_pattern" };
        let loc = self.collection_map(begin, &elements, end);
        self.n(ty, Self::nodes(&node_elements), loc)
    }

    fn b_const_pattern(&mut self, constant: NodeId, ldelim: Option<Range>, pattern: NodeId, rdelim: Option<Range>) -> NodeId {
        let expression = Self::join_opt(self.expr(constant), rdelim);
        self.n("const_pattern", vec![Child::Node(constant), Child::Node(pattern)], Loc { expression, begin: ldelim, end: rdelim, heredoc: false })
    }

    // =====================================================================
    // Visiting

    fn visit(&mut self, node: Option<Node<'_>>, scope: Scope) -> Option<NodeId> {
        node.and_then(|node| self.visit_node(&node, scope))
    }

    fn visit_req(&mut self, node: &Node<'_>, scope: Scope) -> NodeId {
        self.visit_node(node, scope).expect("node compiles to nothing")
    }

    fn visit_all<'pr>(&mut self, nodes: impl IntoIterator<Item = Node<'pr>>, scope: Scope) -> Vec<NodeId> {
        nodes.into_iter().filter_map(|node| self.visit_node(&node, scope)).collect()
    }

    fn visit_statements(&mut self, statements: Option<ruby_prism::StatementsNode<'_>>, scope: Scope) -> Option<NodeId> {
        let statements = statements?;
        let body = self.visit_all(statements.body().iter(), scope);
        self.b_compstmt(body)
    }

    fn visit_arguments(&mut self, arguments: Option<ruby_prism::ArgumentsNode<'_>>, scope: Scope) -> Vec<NodeId> {
        match arguments {
            Some(arguments) => self.visit_all(arguments.arguments().iter(), scope),
            None => Vec::new(),
        }
    }

    fn visit_node(&mut self, node: &Node<'_>, scope: Scope) -> Option<NodeId> {
        Some(match node {
            Node::AliasMethodNode { .. } => {
                let alias = node.as_alias_method_node().unwrap();
                let new = self.visit_req(&alias.new_name(), scope);
                let old = self.visit_req(&alias.old_name(), scope);
                self.alias(range(&alias.keyword_loc()), new, old)
            }
            Node::AliasGlobalVariableNode { .. } => {
                let alias = node.as_alias_global_variable_node().unwrap();
                let new = self.visit_req(&alias.new_name(), scope);
                let old = self.visit_req(&alias.old_name(), scope);
                self.alias(range(&alias.keyword_loc()), new, old)
            }
            Node::AlternationPatternNode { .. } => {
                let alt = node.as_alternation_pattern_node().unwrap();
                let left = self.visit_req(&alt.left(), scope);
                let right = self.visit_req(&alt.right(), scope);
                self.b_binary("match_alt", left, right)
            }
            Node::AndNode { .. } => {
                let and = node.as_and_node().unwrap();
                let left = self.visit_req(&and.left(), scope);
                let right = self.visit_req(&and.right(), scope);
                self.b_logical_op("and", left, right)
            }
            Node::OrNode { .. } => {
                let or = node.as_or_node().unwrap();
                let left = self.visit_req(&or.left(), scope);
                let right = self.visit_req(&or.right(), scope);
                self.b_logical_op("or", left, right)
            }
            Node::ArrayNode { .. } => self.visit_array_node(node, scope),
            Node::ArrayPatternNode { .. } => self.visit_array_pattern_node(node, scope),
            Node::AssocNode { .. } => self.visit_assoc_node(node, scope),
            Node::AssocSplatNode { .. } => {
                let splat = node.as_assoc_splat_node().unwrap();
                let op = range(&splat.operator_loc());
                if scope.in_pattern {
                    let name = splat.value().map(|value| {
                        let r = range(&value.location());
                        (self.text(r).to_vec(), r)
                    });
                    self.b_match_rest(op, name.as_ref().map(|(n, r)| (n.as_slice(), *r)))
                } else if splat.value().is_none() && scope.forward_kwrest {
                    self.b_leaf("forwarded_kwrestarg", op)
                } else {
                    let value = self.visit(splat.value(), scope);
                    match value {
                        Some(value) => self.b_kwsplat(op, value),
                        None => self.n("kwsplat", vec![Child::Nil], Loc::expr(Some(op))),
                    }
                }
            }
            Node::BackReferenceReadNode { .. } => {
                let r = range(&node.location());
                let name = self.text(r).to_vec();
                self.b_named("back_ref", &name, r)
            }
            Node::BeginNode { .. } => return self.visit_begin_node(node, scope),
            Node::BlockArgumentNode { .. } => {
                let arg = node.as_block_argument_node().unwrap();
                let value = self.visit(arg.expression(), scope);
                self.b_block_pass(range(&arg.operator_loc()), value)
            }
            Node::BlockLocalVariableNode { .. } => {
                let r = range(&node.location());
                let name = self.text(r).to_vec();
                self.b_named("shadowarg", &name, r)
            }
            Node::BlockParameterNode { .. } => {
                let param = node.as_block_parameter_node().unwrap();
                let op = range(&param.operator_loc());
                let name = param.name_loc().map(|loc| {
                    let r = range(&loc);
                    (self.text(r).to_vec(), r)
                });
                match name {
                    Some((name, r)) => self.n("blockarg", vec![Child::sym_name(&name)], Loc::expr(Some(op.join(r)))),
                    None => self.n("blockarg", vec![Child::Nil], Loc::expr(Some(op))),
                }
            }
            Node::BreakNode { .. } => {
                let brk = node.as_break_node().unwrap();
                let args = self.visit_arguments(brk.arguments(), scope);
                self.b_keyword_cmd("break", range(&brk.keyword_loc()), args, None)
            }
            Node::NextNode { .. } => {
                let next = node.as_next_node().unwrap();
                let args = self.visit_arguments(next.arguments(), scope);
                self.b_keyword_cmd("next", range(&next.keyword_loc()), args, None)
            }
            Node::ReturnNode { .. } => {
                let ret = node.as_return_node().unwrap();
                let args = self.visit_arguments(ret.arguments(), scope);
                self.b_keyword_cmd("return", range(&ret.keyword_loc()), args, None)
            }
            Node::CallNode { .. } => self.visit_call_node(node, scope),
            Node::CallOperatorWriteNode { .. } => {
                let write = node.as_call_operator_write_node().unwrap();
                let receiver = self.visit(write.receiver(), scope);
                let dot = self.owned_tok(write.call_operator_loc()).map(|t| t.0);
                let selector = self.owned_tok(write.message_loc());
                let lhs = self.b_call_method(
                    receiver,
                    dot.as_deref(),
                    selector.as_ref().map(|_| (write.read_name().as_slice(), selector.as_ref().unwrap().1)),
                    None,
                    Vec::new(),
                    None,
                );
                let op = self.binary_operator(write.binary_operator_loc());
                let value = self.visit_req(&write.value(), scope);
                self.b_op_assign(lhs, &op, value)
            }
            Node::CallAndWriteNode { .. } | Node::CallOrWriteNode { .. } => {
                let (receiver_node, operator_loc, message_loc, read_name, value_node, call_operator_loc) =
                    if let Some(write) = node.as_call_and_write_node() {
                        (write.receiver(), write.operator_loc(), write.message_loc(), write.read_name(), write.value(), write.call_operator_loc())
                    } else {
                        let write = node.as_call_or_write_node().unwrap();
                        (write.receiver(), write.operator_loc(), write.message_loc(), write.read_name(), write.value(), write.call_operator_loc())
                    };
                let receiver = self.visit(receiver_node, scope);
                let dot = self.owned_tok(call_operator_loc).map(|t| t.0);
                let selector = self.owned_tok(message_loc).map(|t| t.1);
                let lhs = self.b_call_method(
                    receiver,
                    dot.as_deref(),
                    selector.map(|r| (read_name.as_slice(), r)),
                    None,
                    Vec::new(),
                    None,
                );
                let op = self.binary_operator(operator_loc);
                let value = self.visit_req(&value_node, scope);
                self.b_op_assign(lhs, &op, value)
            }
            Node::CallTargetNode { .. } => {
                let target = node.as_call_target_node().unwrap();
                let receiver = self.visit_node(&target.receiver(), scope);
                let dot = self.owned_tok(Some(target.call_operator_loc())).map(|t| t.0);
                let selector = self.owned_tok(Some(target.message_loc())).unwrap();
                self.b_attr_asgn(receiver, dot.as_deref(), (&selector.0, selector.1))
            }
            Node::CapturePatternNode { .. } => {
                let capture = node.as_capture_pattern_node().unwrap();
                let value = self.visit_req(&capture.value(), scope);
                let target = self.visit_req(&capture.target().as_node(), scope);
                self.b_binary("match_as", value, target)
            }
            Node::CaseNode { .. } => {
                let case = node.as_case_node().unwrap();
                let predicate = self.visit(case.predicate(), scope);
                let conditions = self.visit_all(case.conditions().iter(), scope);
                let else_clause = case.else_clause();
                let else_t = else_clause.as_ref().map(|e| range(&e.else_keyword_loc()));
                let else_body = self.visit_statements(else_clause.and_then(|e| e.statements()), scope);
                self.b_case("case", range(&case.case_keyword_loc()), predicate, conditions, else_t, else_body, range(&case.end_keyword_loc()))
            }
            Node::CaseMatchNode { .. } => {
                let case = node.as_case_match_node().unwrap();
                let predicate = self.visit(case.predicate(), scope);
                let conditions = self.visit_all(case.conditions().iter(), scope);
                let else_clause = case.else_clause();
                let else_t = else_clause.as_ref().map(|e| range(&e.else_keyword_loc()));
                let else_body = self.visit_statements(else_clause.and_then(|e| e.statements()), scope);
                self.b_case("case_match", range(&case.case_keyword_loc()), predicate, conditions, else_t, else_body, range(&case.end_keyword_loc()))
            }
            Node::ClassNode { .. } => {
                let class = node.as_class_node().unwrap();
                let name = self.visit_req(&class.constant_path(), scope);
                let superclass = self.visit(class.superclass(), scope);
                let body = self.visit(class.body(), scope.without_forwarding());
                let keyword = range(&class.class_keyword_loc());
                let end = range(&class.end_keyword_loc());
                self.n("class", vec![Child::Node(name), Self::opt(superclass), Self::opt(body)], Loc::expr(Some(keyword.join(end))))
            }
            Node::ModuleNode { .. } => {
                let module = node.as_module_node().unwrap();
                let name = self.visit_req(&module.constant_path(), scope);
                let body = self.visit(module.body(), scope.without_forwarding());
                let keyword = range(&module.module_keyword_loc());
                let end = range(&module.end_keyword_loc());
                self.n("module", vec![Child::Node(name), Self::opt(body)], Loc::expr(Some(keyword.join(end))))
            }
            Node::SingletonClassNode { .. } => {
                let sclass = node.as_singleton_class_node().unwrap();
                let expr = self.visit_req(&sclass.expression(), scope);
                let body = self.visit(sclass.body(), scope.without_forwarding());
                let keyword = range(&sclass.class_keyword_loc());
                let end = range(&sclass.end_keyword_loc());
                self.n("sclass", vec![Child::Node(expr), Self::opt(body)], Loc::expr(Some(keyword.join(end))))
            }
            Node::ClassVariableReadNode { .. } => self.variable("cvar", node),
            Node::InstanceVariableReadNode { .. } => self.variable("ivar", node),
            Node::GlobalVariableReadNode { .. } => self.variable("gvar", node),
            Node::ClassVariableTargetNode { .. } => {
                let var = self.variable("cvar", node);
                self.b_assignable(var)
            }
            Node::InstanceVariableTargetNode { .. } => {
                let var = self.variable("ivar", node);
                self.b_assignable(var)
            }
            Node::GlobalVariableTargetNode { .. } => {
                let var = self.variable("gvar", node);
                self.b_assignable(var)
            }
            Node::ClassVariableWriteNode { .. } => {
                let write = node.as_class_variable_write_node().unwrap();
                self.variable_write("cvar", write.name_loc(), Some(write.value()), scope)
            }
            Node::InstanceVariableWriteNode { .. } => {
                let write = node.as_instance_variable_write_node().unwrap();
                self.variable_write("ivar", write.name_loc(), Some(write.value()), scope)
            }
            Node::GlobalVariableWriteNode { .. } => {
                let write = node.as_global_variable_write_node().unwrap();
                self.variable_write("gvar", write.name_loc(), Some(write.value()), scope)
            }
            Node::LocalVariableWriteNode { .. } => {
                let write = node.as_local_variable_write_node().unwrap();
                self.variable_write("ident", write.name_loc(), Some(write.value()), scope)
            }
            Node::ConstantWriteNode { .. } => {
                let write = node.as_constant_write_node().unwrap();
                let r = range(&write.name_loc());
                let name = self.text(r).to_vec();
                let constant = self.b_const(&name, r);
                let lhs = self.b_assignable(constant);
                let value = self.visit(Some(write.value()), scope);
                self.b_assign(lhs, value)
            }
            Node::ClassVariableOperatorWriteNode { .. } => {
                let w = node.as_class_variable_operator_write_node().unwrap();
                self.variable_op_write("cvar", w.name_loc(), w.binary_operator_loc(), w.value(), scope)
            }
            Node::ClassVariableAndWriteNode { .. } => {
                let w = node.as_class_variable_and_write_node().unwrap();
                self.variable_op_write("cvar", w.name_loc(), w.operator_loc(), w.value(), scope)
            }
            Node::ClassVariableOrWriteNode { .. } => {
                let w = node.as_class_variable_or_write_node().unwrap();
                self.variable_op_write("cvar", w.name_loc(), w.operator_loc(), w.value(), scope)
            }
            Node::InstanceVariableOperatorWriteNode { .. } => {
                let w = node.as_instance_variable_operator_write_node().unwrap();
                self.variable_op_write("ivar", w.name_loc(), w.binary_operator_loc(), w.value(), scope)
            }
            Node::InstanceVariableAndWriteNode { .. } => {
                let w = node.as_instance_variable_and_write_node().unwrap();
                self.variable_op_write("ivar", w.name_loc(), w.operator_loc(), w.value(), scope)
            }
            Node::InstanceVariableOrWriteNode { .. } => {
                let w = node.as_instance_variable_or_write_node().unwrap();
                self.variable_op_write("ivar", w.name_loc(), w.operator_loc(), w.value(), scope)
            }
            Node::GlobalVariableOperatorWriteNode { .. } => {
                let w = node.as_global_variable_operator_write_node().unwrap();
                self.variable_op_write("gvar", w.name_loc(), w.binary_operator_loc(), w.value(), scope)
            }
            Node::GlobalVariableAndWriteNode { .. } => {
                let w = node.as_global_variable_and_write_node().unwrap();
                self.variable_op_write("gvar", w.name_loc(), w.operator_loc(), w.value(), scope)
            }
            Node::GlobalVariableOrWriteNode { .. } => {
                let w = node.as_global_variable_or_write_node().unwrap();
                self.variable_op_write("gvar", w.name_loc(), w.operator_loc(), w.value(), scope)
            }
            Node::LocalVariableOperatorWriteNode { .. } => {
                let w = node.as_local_variable_operator_write_node().unwrap();
                self.variable_op_write("ident", w.name_loc(), w.binary_operator_loc(), w.value(), scope)
            }
            Node::LocalVariableAndWriteNode { .. } => {
                let w = node.as_local_variable_and_write_node().unwrap();
                self.variable_op_write("ident", w.name_loc(), w.operator_loc(), w.value(), scope)
            }
            Node::LocalVariableOrWriteNode { .. } => {
                let w = node.as_local_variable_or_write_node().unwrap();
                self.variable_op_write("ident", w.name_loc(), w.operator_loc(), w.value(), scope)
            }
            Node::ConstantOperatorWriteNode { .. } => {
                let w = node.as_constant_operator_write_node().unwrap();
                self.variable_op_write("const", w.name_loc(), w.binary_operator_loc(), w.value(), scope)
            }
            Node::ConstantAndWriteNode { .. } => {
                let w = node.as_constant_and_write_node().unwrap();
                self.variable_op_write("const", w.name_loc(), w.operator_loc(), w.value(), scope)
            }
            Node::ConstantOrWriteNode { .. } => {
                let w = node.as_constant_or_write_node().unwrap();
                self.variable_op_write("const", w.name_loc(), w.operator_loc(), w.value(), scope)
            }
            Node::ConstantReadNode { .. } => {
                let r = range(&node.location());
                let name = self.text(r).to_vec();
                self.b_const(&name, r)
            }
            Node::ConstantTargetNode { .. } => {
                let r = range(&node.location());
                let name = self.text(r).to_vec();
                let constant = self.b_const(&name, r);
                self.b_assignable(constant)
            }
            Node::ConstantPathNode { .. } => {
                let path = node.as_constant_path_node().unwrap();
                self.constant_path(path.parent(), path.delimiter_loc(), path.name_loc(), scope)
            }
            Node::ConstantPathTargetNode { .. } => {
                let path = node.as_constant_path_target_node().unwrap();
                let constant = self.constant_path(path.parent(), path.delimiter_loc(), path.name_loc(), scope);
                self.b_assignable(constant)
            }
            Node::ConstantPathWriteNode { .. } => {
                let write = node.as_constant_path_write_node().unwrap();
                let target = write.target();
                let constant = self.constant_path(target.parent(), target.delimiter_loc(), target.name_loc(), scope);
                let lhs = self.b_assignable(constant);
                let value = self.visit(Some(write.value()), scope);
                self.b_assign(lhs, value)
            }
            Node::ConstantPathOperatorWriteNode { .. } => {
                let w = node.as_constant_path_operator_write_node().unwrap();
                let t = w.target();
                let constant = self.constant_path(t.parent(), t.delimiter_loc(), t.name_loc(), scope);
                let lhs = self.b_assignable(constant);
                let op = self.binary_operator(w.binary_operator_loc());
                let value = self.visit_req(&w.value(), scope);
                self.b_op_assign(lhs, &op, value)
            }
            Node::ConstantPathAndWriteNode { .. } => {
                let w = node.as_constant_path_and_write_node().unwrap();
                let t = w.target();
                let constant = self.constant_path(t.parent(), t.delimiter_loc(), t.name_loc(), scope);
                let lhs = self.b_assignable(constant);
                let op = self.binary_operator(w.operator_loc());
                let value = self.visit_req(&w.value(), scope);
                self.b_op_assign(lhs, &op, value)
            }
            Node::ConstantPathOrWriteNode { .. } => {
                let w = node.as_constant_path_or_write_node().unwrap();
                let t = w.target();
                let constant = self.constant_path(t.parent(), t.delimiter_loc(), t.name_loc(), scope);
                let lhs = self.b_assignable(constant);
                let op = self.binary_operator(w.operator_loc());
                let value = self.visit_req(&w.value(), scope);
                self.b_op_assign(lhs, &op, value)
            }
            Node::DefNode { .. } => self.visit_def_node(node, scope),
            Node::DefinedNode { .. } => {
                let defined = node.as_defined_node().unwrap();
                let keyword = range(&defined.keyword_loc());
                let lparen = defined.lparen_loc().map(|l| range(&l));
                let rparen = defined.rparen_loc().map(|l| range(&l));
                let value = self.visit_req(&defined.value(), scope);
                let multiline = lparen.is_some_and(|lp| self.text(keyword.join(lp)).contains(&b'\n'));
                if multiline {
                    let inner = self.b_begin(lparen, Some(value), rparen);
                    self.b_keyword_cmd("defined?", keyword, vec![inner], None)
                } else {
                    self.b_keyword_cmd("defined?", keyword, vec![value], rparen)
                }
            }
            Node::ElseNode { .. } => {
                return self.visit_statements(node.as_else_node().unwrap().statements(), scope);
            }
            Node::EmbeddedStatementsNode { .. } => {
                let embedded = node.as_embedded_statements_node().unwrap();
                let body = self.visit_statements(embedded.statements(), scope);
                self.b_begin(Some(range(&embedded.opening_loc())), body, Some(range(&embedded.closing_loc())))
            }
            Node::EmbeddedVariableNode { .. } => {
                let variable = node.as_embedded_variable_node().unwrap().variable();
                // The parser gem's lexer emits `#$&` and friends as `tGVAR`.
                if let Node::BackReferenceReadNode { .. } = variable {
                    let r = range(&variable.location());
                    let name = self.text(r).to_vec();
                    return Some(self.b_named("gvar", &name, r));
                }
                return self.visit_node(&variable, scope);
            }
            Node::FalseNode { .. } => self.b_leaf("false", range(&node.location())),
            Node::TrueNode { .. } => self.b_leaf("true", range(&node.location())),
            Node::NilNode { .. } => self.b_leaf("nil", range(&node.location())),
            Node::SelfNode { .. } => self.b_leaf("self", range(&node.location())),
            Node::RedoNode { .. } => self.b_keyword_cmd("redo", range(&node.location()), Vec::new(), None),
            Node::RetryNode { .. } => self.b_keyword_cmd("retry", range(&node.location()), Vec::new(), None),
            Node::FindPatternNode { .. } => {
                let find = node.as_find_pattern_node().unwrap();
                let mut elements = vec![self.visit_req(&find.left().as_node(), scope)];
                elements.extend(self.visit_all(find.requireds().iter(), scope));
                elements.push(self.visit_req(&find.right().as_node(), scope));
                let opening = find.opening_loc().map(|l| range(&l));
                let closing = find.closing_loc().map(|l| range(&l));
                match find.constant() {
                    Some(constant) => {
                        let constant = self.visit_req(&constant, scope);
                        let pattern = self.b_pattern_collection("find_pattern", None, elements, None);
                        self.b_const_pattern(constant, opening, pattern, closing)
                    }
                    None => self.b_pattern_collection("find_pattern", opening, elements, closing),
                }
            }
            Node::FloatNode { .. } => {
                let value = node.as_float_node().unwrap().value();
                let literal = self.n("float", vec![Child::Float(value)], Loc::expr(Some(range(&node.location()))));
                self.apply_sign_fold(literal)
            }
            Node::IntegerNode { .. } => {
                let (negative, digits) = integer_child(node.as_integer_node().unwrap().value());
                let text = integer_text(negative, &digits);
                let literal = self.n("int", vec![Child::Int(text.into())], Loc::expr(Some(range(&node.location()))));
                self.apply_sign_fold(literal)
            }
            Node::RationalNode { .. } => {
                let text = self.rational_value(node);
                let literal = self.n("rational", vec![Child::Rational(text.into())], Loc::expr(Some(range(&node.location()))));
                self.apply_sign_fold(literal)
            }
            Node::ImaginaryNode { .. } => {
                let numeric = node.as_imaginary_node().unwrap().numeric();
                let imaginary = match &numeric {
                    Node::IntegerNode { .. } => {
                        let (negative, digits) = integer_child(numeric.as_integer_node().unwrap().value());
                        integer_text(negative, &digits)
                    }
                    Node::FloatNode { .. } => crate::ruby_format::float_to_s(numeric.as_float_node().unwrap().value()),
                    Node::RationalNode { .. } => self.rational_value(&numeric),
                    _ => "0".to_string(),
                };
                let literal = self.n("complex", vec![Child::Complex(complex_text(&imaginary).into())], Loc::expr(Some(range(&node.location()))));
                self.apply_sign_fold(literal)
            }
            Node::ForNode { .. } => {
                let for_node = node.as_for_node().unwrap();
                let index = self.visit_req(&for_node.index(), scope);
                let collection = self.visit_req(&for_node.collection(), scope);
                let body = self.visit_statements(for_node.statements(), scope);
                let keyword = range(&for_node.for_keyword_loc());
                let end = range(&for_node.end_keyword_loc());
                self.n("for", vec![Child::Node(index), Child::Node(collection), Self::opt(body)], Loc::expr(Some(keyword.join(end))))
            }
            Node::ForwardingArgumentsNode { .. } => self.b_leaf("forwarded_args", range(&node.location())),
            Node::ForwardingParameterNode { .. } => self.b_leaf("forward_arg", range(&node.location())),
            Node::ForwardingSuperNode { .. } => {
                let zsuper = node.as_forwarding_super_node().unwrap();
                let start = node.location().start();
                let call = self.b_keyword_cmd("zsuper", Range::new(start, start + 5), Vec::new(), None);
                match zsuper.block() {
                    Some(block) => self.visit_block(call, &block, scope),
                    None => call,
                }
            }
            Node::HashNode { .. } => {
                let hash = node.as_hash_node().unwrap();
                let elements = self.visit_all(hash.elements().iter(), scope);
                self.b_associate(Some(range(&hash.opening_loc())), elements, Some(range(&hash.closing_loc())))
            }
            Node::KeywordHashNode { .. } => {
                let hash = node.as_keyword_hash_node().unwrap();
                let elements = self.visit_all(hash.elements().iter(), scope);
                self.b_associate(None, elements, None)
            }
            Node::HashPatternNode { .. } => {
                let pattern = node.as_hash_pattern_node().unwrap();
                let mut elements = self.visit_all(pattern.elements().iter(), scope);
                if let Some(rest) = pattern.rest() {
                    elements.extend(self.visit_node(&rest, scope));
                }
                let opening = pattern.opening_loc().map(|l| range(&l));
                let closing = pattern.closing_loc().map(|l| range(&l));
                match pattern.constant() {
                    Some(constant) => {
                        let constant = self.visit_req(&constant, scope);
                        let inner = self.b_pattern_collection("hash_pattern", None, elements, None);
                        self.b_const_pattern(constant, opening, inner, closing)
                    }
                    None => self.b_pattern_collection("hash_pattern", opening, elements, closing),
                }
            }
            Node::IfNode { .. } => self.visit_if_node(node, scope),
            Node::UnlessNode { .. } => self.visit_unless_node(node, scope),
            Node::InNode { .. } => self.visit_in_node(node, scope),
            Node::IndexOperatorWriteNode { .. } | Node::IndexAndWriteNode { .. } | Node::IndexOrWriteNode { .. } => {
                self.visit_index_write(node, scope)
            }
            Node::IndexTargetNode { .. } => {
                let target = node.as_index_target_node().unwrap();
                let receiver = self.visit_req(&target.receiver(), scope);
                let args = self.visit_arguments(target.arguments(), scope);
                self.b_index(b"[]=", Some(receiver), args, Some(range(&target.closing_loc())))
            }
            Node::InterpolatedRegularExpressionNode { .. } => {
                let regexp = node.as_interpolated_regular_expression_node().unwrap();
                let opening = range(&regexp.opening_loc());
                let parts = self.string_nodes_from_interpolation(regexp.parts().iter().collect(), Some(self.text(opening).to_vec()), scope);
                self.regexp(opening, parts, range(&regexp.closing_loc()))
            }
            Node::InterpolatedMatchLastLineNode { .. } => {
                let regexp = node.as_interpolated_match_last_line_node().unwrap();
                let opening = range(&regexp.opening_loc());
                let parts = self.string_nodes_from_interpolation(regexp.parts().iter().collect(), Some(self.text(opening).to_vec()), scope);
                self.regexp(opening, parts, range(&regexp.closing_loc()))
            }
            Node::InterpolatedStringNode { .. } => {
                let string = node.as_interpolated_string_node().unwrap();
                let opening = string.opening_loc().map(|l| range(&l));
                let opening_text = opening.map(|r| self.text(r).to_vec());
                if opening_text.as_deref().is_some_and(|t| t.starts_with(b"<<")) {
                    let parts = string.parts().iter().map(Part::Node).collect();
                    return Some(self.visit_heredoc("dstr", opening.unwrap(), parts, range(&string.closing_loc().unwrap()), scope));
                }
                let parts = self.string_nodes_from_interpolation(string.parts().iter().collect(), opening_text, scope);
                let closing = string.closing_loc().map(|l| range(&l));
                let begin = opening.map(|r| self.tok_at(r));
                let begin = begin.map(|t| Tok { text: t.text, range: t.range });
                let begin_owned = begin.map(|t| (t.text.to_vec(), t.range));
                self.b_string_compose(begin_owned.as_ref().map(|(text, r)| Tok { text, range: *r }), parts, closing)
            }
            Node::InterpolatedSymbolNode { .. } => {
                let symbol = node.as_interpolated_symbol_node().unwrap();
                let opening = symbol.opening_loc().map(|l| range(&l));
                let opening_text = opening.map(|r| self.text(r).to_vec());
                let parts = self.string_nodes_from_interpolation(symbol.parts().iter().collect(), opening_text, scope);
                self.b_symbol_compose(opening, parts, symbol.closing_loc().map(|l| range(&l)))
            }
            Node::InterpolatedXStringNode { .. } => {
                let xstring = node.as_interpolated_x_string_node().unwrap();
                let opening = range(&xstring.opening_loc());
                if self.text(opening).starts_with(b"<<") {
                    let parts = xstring.parts().iter().map(Part::Node).collect();
                    return Some(self.visit_heredoc("xstr", opening, parts, range(&xstring.closing_loc()), scope));
                }
                let opening_text = self.text(opening).to_vec();
                let parts = self.string_nodes_from_interpolation(xstring.parts().iter().collect(), Some(opening_text.clone()), scope);
                self.b_xstring_compose(Some(Tok { text: &opening_text, range: opening }), parts, Some(range(&xstring.closing_loc())))
            }
            Node::ItLocalVariableReadNode { .. } => {
                self.n("lvar", vec![Child::sym_name(b"it")], Loc::expr(Some(range(&node.location()))))
            }
            Node::ItParametersNode { .. } => self.b_args(None, Vec::new(), None),
            Node::KeywordRestParameterNode { .. } => {
                let param = node.as_keyword_rest_parameter_node().unwrap();
                let op = range(&param.operator_loc());
                let name = param.name_loc().map(|l| {
                    let r = range(&l);
                    (self.text(r).to_vec(), r)
                });
                self.b_arg_prefix("kwrestarg", op, name.as_ref().map(|(n, r)| (n.as_slice(), *r)))
            }
            Node::LambdaNode { .. } => self.visit_lambda_node(node, scope),
            Node::LocalVariableReadNode { .. } => {
                let r = range(&node.location());
                let name = node.as_local_variable_read_node().unwrap().name();
                self.n("lvar", vec![Child::sym_name(name.as_slice())], Loc::expr(Some(r)))
            }
            Node::LocalVariableTargetNode { .. } => {
                let r = range(&node.location());
                let name = node.as_local_variable_target_node().unwrap().name();
                if scope.in_pattern {
                    self.b_match_var(name.as_slice(), r)
                } else {
                    let ident = self.n("ident", vec![Child::sym_name(self.text(r).to_vec().as_slice())], Loc::expr(Some(r)));
                    self.b_assignable(ident)
                }
            }
            Node::MatchPredicateNode { .. } => {
                let m = node.as_match_predicate_node().unwrap();
                let value = self.visit_req(&m.value(), scope);
                let pattern = self.visit_req(&m.pattern(), scope.pattern(true));
                self.b_binary("match_pattern_p", value, pattern)
            }
            Node::MatchRequiredNode { .. } => {
                let m = node.as_match_required_node().unwrap();
                let value = self.visit_req(&m.value(), scope);
                let pattern = self.visit_req(&m.pattern(), scope.pattern(true));
                self.b_binary("match_pattern", value, pattern)
            }
            Node::MatchWriteNode { .. } => {
                let call = node.as_match_write_node().unwrap().call();
                let receiver = self.visit_req(&call.receiver().unwrap(), scope);
                let arg = self.visit_req(&call.arguments().unwrap().arguments().iter().next().unwrap(), scope);
                self.b_match_op(receiver, arg)
            }
            Node::ErrorRecoveryNode { .. } => self.b_leaf("missing", range(&node.location())),
            Node::MultiTargetNode { .. } => {
                let target = node.as_multi_target_node().unwrap();
                // In an assignment the parser gem reads `((a, b))` as one
                // `mlhs` of `a` and `b` spanning the outer parentheses;
                // parameters keep the nesting.
                let mut innermost = node.as_multi_target_node().unwrap();
                if !scope.in_destructure {
                    while let Some(inner) = sole_nested_multi_target(&innermost) {
                        innermost = inner;
                    }
                }
                let mut elements: Vec<Node<'_>> = innermost.lefts().iter().collect();
                if let Some(rest) = innermost.rest() {
                    if !matches!(rest, Node::ImplicitRestNode { .. }) {
                        elements.push(rest);
                    }
                }
                elements.extend(innermost.rights().iter());
                let items = self.visit_all(elements, scope);
                self.b_multi_lhs(target.lparen_loc().map(|l| range(&l)), items, target.rparen_loc().map(|l| range(&l)))
            }
            Node::MultiWriteNode { .. } => self.visit_multi_write_node(node, scope),
            Node::NoKeywordsParameterNode { .. } => {
                let param = node.as_no_keywords_parameter_node().unwrap();
                let r = range(&param.operator_loc()).join(range(&param.keyword_loc()));
                if scope.in_pattern {
                    self.b_leaf("match_nil_pattern", r)
                } else {
                    self.b_leaf("kwnilarg", r)
                }
            }
            Node::NoBlockParameterNode { .. } => {
                let param = node.as_no_block_parameter_node().unwrap();
                let r = range(&param.operator_loc()).join(range(&param.keyword_loc()));
                self.b_leaf("blocknilarg", r)
            }
            Node::NumberedReferenceReadNode { .. } => {
                let number = node.as_numbered_reference_read_node().unwrap().number();
                self.n("nth_ref", vec![Child::Int(number.to_string().into())], Loc::expr(Some(range(&node.location()))))
            }
            Node::OptionalKeywordParameterNode { .. } => {
                let param = node.as_optional_keyword_parameter_node().unwrap();
                let name_range = range(&param.name_loc());
                let value = self.visit_req(&param.value(), scope);
                let expression = Self::join_opt(Some(name_range), self.expr(value));
                self.n("kwoptarg", vec![Child::sym_name(param.name().as_slice()), Child::Node(value)], Loc::expr(expression))
            }
            Node::OptionalParameterNode { .. } => {
                let param = node.as_optional_parameter_node().unwrap();
                let name_range = range(&param.name_loc());
                let name = self.text(name_range).to_vec();
                let value = self.visit_req(&param.value(), scope);
                let expression = Self::join_opt(Some(name_range), self.expr(value));
                self.n("optarg", vec![Child::sym_name(&name), Child::Node(value)], Loc::expr(expression))
            }
            Node::RequiredKeywordParameterNode { .. } => {
                let param = node.as_required_keyword_parameter_node().unwrap();
                let r = range(&param.name_loc());
                self.n("kwarg", vec![Child::sym_name(param.name().as_slice())], Loc::expr(Some(r)))
            }
            Node::RequiredParameterNode { .. } => {
                let r = range(&node.location());
                let name = self.text(r).to_vec();
                self.n("arg", vec![Child::sym_name(&name)], Loc::expr(Some(r)))
            }
            Node::RestParameterNode { .. } => {
                let param = node.as_rest_parameter_node().unwrap();
                let op = range(&param.operator_loc());
                let name = param.name_loc().map(|l| {
                    let r = range(&l);
                    (self.text(r).to_vec(), r)
                });
                self.b_arg_prefix("restarg", op, name.as_ref().map(|(n, r)| (n.as_slice(), *r)))
            }
            Node::ParenthesesNode { .. } => {
                let parens = node.as_parentheses_node().unwrap();
                let body = self.visit(parens.body(), scope);
                self.b_begin(Some(range(&parens.opening_loc())), body, Some(range(&parens.closing_loc())))
            }
            Node::PinnedExpressionNode { .. } => {
                let pinned = node.as_pinned_expression_node().unwrap();
                let inner = self.visit_req(&pinned.expression(), scope.pattern(false));
                let expression = self.b_begin(Some(range(&pinned.lparen_loc())), Some(inner), Some(range(&pinned.rparen_loc())));
                let loc = self.unary_op_map(range(&pinned.operator_loc()), Some(expression));
                self.n("pin", vec![Child::Node(expression)], loc)
            }
            Node::PinnedVariableNode { .. } => {
                let pinned = node.as_pinned_variable_node().unwrap();
                let var = self.visit_req(&pinned.variable(), scope);
                let loc = self.unary_op_map(range(&pinned.operator_loc()), Some(var));
                self.n("pin", vec![Child::Node(var)], loc)
            }
            Node::PostExecutionNode { .. } => {
                let post = node.as_post_execution_node().unwrap();
                let body = self.visit_statements(post.statements(), scope);
                let keyword = range(&post.keyword_loc());
                let loc = Loc::expr(Some(keyword.join(range(&post.closing_loc()))));
                self.n("postexe", vec![Self::opt(body)], loc)
            }
            Node::PreExecutionNode { .. } => {
                let pre = node.as_pre_execution_node().unwrap();
                let body = self.visit_statements(pre.statements(), scope);
                let keyword = range(&pre.keyword_loc());
                let loc = Loc::expr(Some(keyword.join(range(&pre.closing_loc()))));
                self.n("preexe", vec![Self::opt(body)], loc)
            }
            Node::ProgramNode { .. } => {
                return self.visit_statements(Some(node.as_program_node().unwrap().statements()), scope);
            }
            Node::StatementsNode { .. } => {
                return self.visit_statements(node.as_statements_node(), scope);
            }
            Node::RangeNode { .. } => {
                let r = node.as_range_node().unwrap();
                let left = self.visit(r.left(), scope);
                let right = self.visit(r.right(), scope);
                let ty = if r.is_exclude_end() { "erange" } else { "irange" };
                self.b_range(ty, left, range(&r.operator_loc()), right)
            }
            Node::FlipFlopNode { .. } => {
                let r = node.as_flip_flop_node().unwrap();
                let left = self.visit(r.left(), scope);
                let right = self.visit(r.right(), scope);
                let ty = if r.is_exclude_end() { "erange" } else { "irange" };
                self.b_range(ty, left, range(&r.operator_loc()), right)
            }
            Node::RegularExpressionNode { .. } => {
                let regexp = node.as_regular_expression_node().unwrap();
                self.regular_expression(regexp.opening_loc(), regexp.content_loc(), regexp.closing_loc())
            }
            Node::MatchLastLineNode { .. } => {
                let regexp = node.as_match_last_line_node().unwrap();
                self.regular_expression(regexp.opening_loc(), regexp.content_loc(), regexp.closing_loc())
            }
            Node::RescueModifierNode { .. } => {
                let rescue = node.as_rescue_modifier_node().unwrap();
                let expression = self.visit(Some(rescue.expression()), scope);
                let rescue_expression = self.visit(Some(rescue.rescue_expression()), scope);
                let body = self.b_rescue_body(range(&rescue.keyword_loc()), None, None, None, rescue_expression);
                return self.b_begin_body(expression, vec![body], None, None, None, None);
            }
            Node::ShareableConstantNode { .. } => {
                return self.visit_node(&node.as_shareable_constant_node().unwrap().write(), scope);
            }
            Node::SourceEncodingNode { .. } => {
                let r = range(&node.location());
                let inner = self.tree.add("const", vec![Child::Nil, Child::sym_name(b"Encoding")], None);
                self.n("const", vec![Child::Node(inner), Child::sym_name(b"UTF_8")], Loc::expr(Some(r)))
            }
            Node::SourceFileNode { .. } => {
                let r = range(&node.location());
                let name = self.file_name.clone();
                self.n("str", vec![Child::Str(name.into())], Loc::expr(Some(r)))
            }
            Node::SourceLineNode { .. } => {
                let r = range(&node.location());
                let line = self.tree.line_for(r.start);
                self.n("int", vec![Child::Int(line.to_string().into())], Loc::expr(Some(r)))
            }
            Node::SplatNode { .. } => {
                let splat = node.as_splat_node().unwrap();
                let op = range(&splat.operator_loc());
                if splat.expression().is_none() && scope.forward_rest {
                    self.b_leaf("forwarded_restarg", op)
                } else if scope.in_destructure {
                    let name = splat.expression().map(|e| {
                        let r = range(&e.location());
                        (self.text(r).to_vec(), r)
                    });
                    self.b_arg_prefix("restarg", op, name.as_ref().map(|(n, r)| (n.as_slice(), *r)))
                } else if scope.in_pattern {
                    let name = splat.expression().map(|e| {
                        let r = range(&e.location());
                        (self.text(r).to_vec(), r)
                    });
                    self.b_match_rest(op, name.as_ref().map(|(n, r)| (n.as_slice(), *r)))
                } else {
                    let value = self.visit(splat.expression(), scope);
                    self.b_splat(op, value)
                }
            }
            Node::StringNode { .. } => self.visit_string_node(node, scope),
            Node::SuperNode { .. } => {
                let sup = node.as_super_node().unwrap();
                let mut args = self.visit_arguments(sup.arguments(), scope);
                let mut block = sup.block();
                if let Some(Node::BlockArgumentNode { .. }) = block {
                    args.extend(self.visit_node(&block.take().unwrap(), scope));
                }
                let call = self.b_keyword_cmd("super", range(&sup.keyword_loc()), args, sup.rparen_loc().map(|l| range(&l)));
                match block {
                    Some(block) => {
                        let block = block.as_block_node().unwrap();
                        self.visit_block(call, &block, scope)
                    }
                    None => call,
                }
            }
            Node::SymbolNode { .. } => self.visit_symbol_node(node),
            Node::UndefNode { .. } => {
                let undef = node.as_undef_node().unwrap();
                let names = self.visit_all(undef.names().iter(), scope);
                self.b_keyword_cmd("undef", range(&undef.keyword_loc()), names, None)
            }
            Node::UntilNode { .. } => {
                let until = node.as_until_node().unwrap();
                let keyword = range(&until.until_keyword_loc());
                let predicate = self.visit_req(&until.predicate(), scope);
                let body = self.visit_statements(until.statements(), scope);
                if node.location().start() == keyword.start {
                    self.b_loop("until", keyword, predicate, body, range(&until.end_keyword_loc().unwrap()))
                } else {
                    self.b_loop_mod("until", body.unwrap(), predicate)
                }
            }
            Node::WhileNode { .. } => {
                let w = node.as_while_node().unwrap();
                let keyword = range(&w.while_keyword_loc());
                let predicate = self.visit_req(&w.predicate(), scope);
                let body = self.visit_statements(w.statements(), scope);
                if node.location().start() == keyword.start {
                    self.b_loop("while", keyword, predicate, body, range(&w.end_keyword_loc().unwrap()))
                } else {
                    self.b_loop_mod("while", body.unwrap(), predicate)
                }
            }
            Node::WhenNode { .. } => {
                let when = node.as_when_node().unwrap();
                let conditions = self.visit_all(when.conditions().iter(), scope);
                let body = self.visit_statements(when.statements(), scope);
                self.b_when(range(&when.when_keyword_loc()), conditions, body)
            }
            Node::XStringNode { .. } => {
                let xstring = node.as_x_string_node().unwrap();
                let opening = range(&xstring.opening_loc());
                if self.text(opening).starts_with(b"<<") {
                    let content = range(&xstring.content_loc());
                    let part = Part::Str { unescaped: xstring.unescaped().to_vec(), content, location: content };
                    return Some(self.visit_heredoc("xstr", opening, vec![part], range(&xstring.closing_loc()), scope));
                }
                let content = range(&xstring.content_loc());
                let opening_text = self.text(opening).to_vec();
                let parts = if content.start == content.end {
                    Vec::new()
                } else if self.text(content).contains(&b'\n') {
                    let escaped = self.text(content).to_vec();
                    self.string_nodes_from_line_continuations(xstring.unescaped(), &escaped, content.start, Some(&opening_text))
                } else {
                    vec![self.b_string_internal(xstring.unescaped().to_vec(), content)]
                };
                self.b_xstring_compose(Some(Tok { text: &opening_text, range: opening }), parts, Some(range(&xstring.closing_loc())))
            }
            Node::YieldNode { .. } => {
                let y = node.as_yield_node().unwrap();
                let args = self.visit_arguments(y.arguments(), scope);
                self.b_keyword_cmd("yield", range(&y.keyword_loc()), args, y.rparen_loc().map(|l| range(&l)))
            }
            Node::ImplicitNode { .. } | Node::ImplicitRestNode { .. } => return None,
            Node::BlockNode { .. }
            | Node::BlockParametersNode { .. }
            | Node::ParametersNode { .. }
            | Node::ArgumentsNode { .. }
            | Node::EnsureNode { .. }
            | Node::RescueNode { .. }
            | Node::NumberedParametersNode { .. } => {
                panic!("cannot directly compile {node:?}")
            }
        })
    }

    // ---------------------------------------------------------------------
    // Visitor helpers

    fn alias(&mut self, keyword: Range, new: NodeId, old: NodeId) -> NodeId {
        let loc = self.keyword_map(keyword, &[Some(new), Some(old)], None);
        self.n("alias", vec![Child::Node(new), Child::Node(old)], loc)
    }

    fn binary_operator(&self, location: Location<'_>) -> Vec<u8> {
        let mut text = self.text(range(&location)).to_vec();
        if text.last() == Some(&b'=') {
            text.pop();
        }
        text
    }

    fn variable(&mut self, ty: &'static str, node: &Node<'_>) -> NodeId {
        let r = range(&node.location());
        let name = self.text(r).to_vec();
        self.b_named(ty, &name, r)
    }

    fn variable_write(&mut self, ty: &'static str, name_loc: Location<'_>, value: Option<Node<'_>>, scope: Scope) -> NodeId {
        let r = range(&name_loc);
        let name = self.text(r).to_vec();
        let var = self.b_named(ty, &name, r);
        let lhs = self.b_assignable(var);
        let value = self.visit(value, scope);
        self.b_assign(lhs, value)
    }

    fn variable_op_write(&mut self, ty: &'static str, name_loc: Location<'_>, operator: Location<'_>, value: Node<'_>, scope: Scope) -> NodeId {
        let r = range(&name_loc);
        let name = self.text(r).to_vec();
        let var = if ty == "const" { self.b_const(&name, r) } else { self.b_named(ty, &name, r) };
        let lhs = self.b_assignable(var);
        let op = self.binary_operator(operator);
        let value = self.visit_req(&value, scope);
        self.b_op_assign(lhs, &op, value)
    }

    fn constant_path(&mut self, parent: Option<Node<'_>>, delimiter: Location<'_>, name_loc: Location<'_>, scope: Scope) -> NodeId {
        let name_range = range(&name_loc);
        let name = self.text(name_range).to_vec();
        match parent {
            None => self.b_const_global(range(&delimiter), &name, name_range),
            Some(parent) => {
                let scope_node = self.visit_req(&parent, scope);
                self.b_const_fetch(scope_node, &name, name_range)
            }
        }
    }

    fn rational_value(&self, node: &Node<'_>) -> String {
        let rational = node.as_rational_node().unwrap();
        rational_text(integer_child(rational.numerator()), integer_child(rational.denominator()))
    }

    fn regexp(&mut self, opening: Range, parts: Vec<NodeId>, closing: Range) -> NodeId {
        let end = Range::new(closing.start, closing.start + 1);
        let options_range = Range::new(closing.start + 1, closing.end);
        let options_text = self.text(options_range).to_vec();
        let options = self.b_regexp_options(&options_text, options_range);
        self.b_regexp_compose(opening, parts, end, options)
    }

    fn regular_expression(&mut self, opening: Location<'_>, content: Location<'_>, closing: Location<'_>) -> NodeId {
        let opening = range(&opening);
        let content = range(&content);
        let opening_text = self.text(opening).to_vec();
        let unescaped = regexp_value(self.text(content), &opening_text);
        let parts = if content.start == content.end {
            Vec::new()
        } else if self.text(content).contains(&b'\n') {
            let escaped = self.text(content).to_vec();
            self.string_nodes_from_line_continuations(&unescaped, &escaped, content.start, Some(&opening_text))
        } else {
            vec![self.b_string_internal(unescaped, content)]
        };
        self.regexp(opening, parts, range(&closing))
    }

    fn visit_array_node(&mut self, node: &Node<'_>, scope: Scope) -> NodeId {
        let array = node.as_array_node().unwrap();
        let opening = array.opening_loc().map(|l| range(&l));
        let opening_text = opening.map(|r| self.text(r).to_vec());
        let percent = starts_with_any(opening_text.as_deref(), &[b"%w", b"%W", b"%i", b"%I"]);
        let elements = if percent {
            let mut elements = Vec::new();
            for element in array.elements().iter() {
                match &element {
                    Node::StringNode { .. } => {
                        let string = element.as_string_node().unwrap();
                        let content = range(&string.content_loc());
                        if self.text(content).contains(&b'\n') {
                            let escaped = self.text(content).to_vec();
                            let nodes = self.string_nodes_from_line_continuations(string.unescaped(), &escaped, content.start, opening_text.as_deref());
                            elements.extend(nodes);
                        } else {
                            elements.push(self.b_string_internal(string.unescaped().to_vec(), content));
                        }
                    }
                    Node::InterpolatedStringNode { .. } => {
                        let string = element.as_interpolated_string_node().unwrap();
                        let parts = self.string_nodes_from_interpolation(string.parts().iter().collect(), opening_text.clone(), scope);
                        let begin = string.opening_loc().map(|l| range(&l));
                        let begin_text = begin.map(|r| self.text(r).to_vec());
                        let tok = begin.map(|r| (begin_text.clone().unwrap(), r));
                        let composed = self.b_string_compose(tok.as_ref().map(|(t, r)| Tok { text: t, range: *r }), parts, string.closing_loc().map(|l| range(&l)));
                        elements.push(composed);
                    }
                    _ => elements.extend(self.visit_node(&element, scope)),
                }
            }
            elements
        } else {
            self.visit_all(array.elements().iter(), scope)
        };
        self.b_array(opening, elements, array.closing_loc().map(|l| range(&l)))
    }

    fn visit_array_pattern_node(&mut self, node: &Node<'_>, scope: Scope) -> NodeId {
        let pattern = node.as_array_pattern_node().unwrap();
        let mut elements: Vec<Node<'_>> = pattern.requireds().iter().collect();
        let rest = pattern.rest();
        let implicit_rest = matches!(rest, Some(Node::ImplicitRestNode { .. }));
        if let Some(explicit_rest) = pattern.rest().filter(|_| !implicit_rest) {
            elements.push(explicit_rest);
        }
        elements.extend(pattern.posts().iter());
        let mut visited = self.visit_all(elements, scope);
        if implicit_rest {
            let comma = range(&rest.unwrap().location());
            let last = visited.pop().unwrap();
            let expression = Self::join_opt(self.expr(last), Some(comma));
            visited.push(self.n("match_with_trailing_comma", vec![Child::Node(last)], Loc::expr(expression)));
        }
        let opening = pattern.opening_loc().map(|l| range(&l));
        let closing = pattern.closing_loc().map(|l| range(&l));
        match pattern.constant() {
            Some(constant) => {
                let constant = self.visit_req(&constant, scope);
                let inner = if visited.is_empty() {
                    self.b_array_pattern(opening, visited, closing)
                } else {
                    self.b_array_pattern(None, visited, None)
                };
                self.b_const_pattern(constant, opening, inner, closing)
            }
            None => self.b_array_pattern(opening, visited, closing),
        }
    }

    fn visit_assoc_node(&mut self, node: &Node<'_>, scope: Scope) -> NodeId {
        let assoc = node.as_assoc_node().unwrap();
        let key = assoc.key();
        let value = assoc.value();
        if let Node::ImplicitNode { .. } = value {
            if scope.in_pattern {
                if let Some(symbol) = key.as_symbol_node() {
                    if symbol.opening_loc().is_none() {
                        let r = range(&key.location());
                        let name_l = Range::new(r.start, r.end - 1);
                        return self.n("match_var", vec![Child::sym_name(symbol.unescaped())], Loc::expr(Some(name_l)).with_expression(Some(r)));
                    }
                    let content = range(&symbol.content_loc());
                    let opening = range(&symbol.opening_loc().unwrap());
                    let closing = range(&symbol.closing_loc().unwrap());
                    let expression = Some(opening.join(content).join(closing));
                    return self.n("match_var", vec![Child::sym_name(symbol.unescaped())], Loc::expr(expression));
                }
                // Interpolated keys are a syntax error in parser.
                let r = range(&key.location());
                return self.n("match_var", vec![Child::sym_name(self.text(r).to_vec().as_slice())], Loc::expr(Some(r)));
            }
            let implicit = value.as_implicit_node().unwrap().value();
            let symbol = key.as_symbol_node().unwrap();
            let content = range(&symbol.content_loc());
            let implicit_value = match &implicit {
                Node::CallNode { .. } => {
                    let call = implicit.as_call_node().unwrap();
                    let message = range(&call.message_loc().unwrap());
                    self.b_call_method(None, None, Some((call.name().as_slice(), message)), None, Vec::new(), None)
                }
                Node::ConstantReadNode { .. } => {
                    let name = implicit.as_constant_read_node().unwrap().name();
                    self.b_const(name.as_slice(), content)
                }
                Node::LocalVariableReadNode { .. } => {
                    let name = implicit.as_local_variable_read_node().unwrap().name();
                    self.n("lvar", vec![Child::sym_name(name.as_slice())], Loc::expr(Some(content)))
                }
                _ => {
                    let r = range(&implicit.location());
                    self.n("lvar", vec![Child::sym_name(self.text(content).to_vec().as_slice())], Loc::expr(Some(r)))
                }
            };
            return self.b_pair_keyword(symbol.unescaped(), range(&key.location()), implicit_value);
        }
        if assoc.operator_loc().is_some() {
            let key = self.visit_req(&key, scope);
            let value = self.visit_req(&value, scope);
            return self.b_pair(key, value);
        }
        if let Some(symbol) = key.as_symbol_node() {
            if symbol.opening_loc().is_none() {
                let value = self.visit_req(&value, scope);
                return self.b_pair_keyword(symbol.unescaped(), range(&key.location()), value);
            }
        }
        let (opening, closing, parts) = if let Some(symbol) = key.as_symbol_node() {
            let opening = range(&symbol.opening_loc().unwrap());
            let opening_text = self.text(opening).to_vec();
            let content = range(&symbol.content_loc());
            let parts = if content.start == content.end {
                Vec::new()
            } else if self.text(content).contains(&b'\n') {
                let escaped = self.text(content).to_vec();
                self.string_nodes_from_line_continuations(symbol.unescaped(), &escaped, content.start, Some(&opening_text))
            } else {
                vec![self.b_string_internal(symbol.unescaped().to_vec(), content)]
            };
            (opening, range(&symbol.closing_loc().unwrap()), parts)
        } else {
            let symbol = key.as_interpolated_symbol_node().unwrap();
            let opening = range(&symbol.opening_loc().unwrap());
            let parts = self.visit_all(symbol.parts().iter(), scope);
            (opening, range(&symbol.closing_loc().unwrap()), parts)
        };
        let value = self.visit_req(&value, scope);
        self.b_pair_quoted(opening, parts, closing, value)
    }

    fn visit_begin_node(&mut self, node: &Node<'_>, scope: Scope) -> Option<NodeId> {
        let begin = node.as_begin_node().unwrap();
        let mut rescue_bodies = Vec::new();
        let mut rescue_clause = begin.rescue_clause();
        while let Some(clause) = rescue_clause {
            let find_start = clause
                .reference()
                .map(|r| r.location().end())
                .or_else(|| clause.exceptions().last().map(|e| e.location().end()))
                .unwrap_or_else(|| clause.keyword_loc().end());
            let find_end = clause
                .statements()
                .map(|s| s.location().start())
                .or_else(|| clause.subsequent().map(|s| s.location().start()))
                .or_else(|| begin.else_clause().map(|e| e.location().start()))
                .or_else(|| begin.ensure_clause().map(|e| e.location().start()))
                .or_else(|| begin.end_keyword_loc().map(|l| l.start()))
                .unwrap_or(find_start + 1);
            let exceptions = if clause.exceptions().is_empty() {
                None
            } else {
                let list = self.visit_all(clause.exceptions().iter(), scope);
                Some(self.b_array(None, list, None))
            };
            let reference = self.visit(clause.reference(), scope);
            let then = self.srange_semicolon(find_start, Some(find_end));
            let statements = self.visit_statements(clause.statements(), scope);
            rescue_bodies.push(self.b_rescue_body(range(&clause.keyword_loc()), exceptions, reference, then, statements));
            rescue_clause = clause.subsequent();
        }
        let statements = self.visit_statements(begin.statements(), scope);
        let else_clause = begin.else_clause();
        let else_t = else_clause.as_ref().map(|e| range(&e.else_keyword_loc()));
        let else_body = self.visit_statements(else_clause.and_then(|e| e.statements()), scope);
        let ensure_clause = begin.ensure_clause();
        let ensure_t = ensure_clause.as_ref().map(|e| range(&e.ensure_keyword_loc()));
        let ensure_body = self.visit_statements(ensure_clause.and_then(|e| e.statements()), scope);
        let body = self.b_begin_body(statements, rescue_bodies, else_t, else_body, ensure_t, ensure_body);
        match begin.begin_keyword_loc() {
            Some(keyword) => Some(self.b_begin_keyword(range(&keyword), body, begin.end_keyword_loc().map(|l| range(&l)))),
            None => body,
        }
    }

    /// The [`SignFold`] for a unary `-@` or `+@` call written as an operator
    /// followed by whitespace and an operand that starts with a numeric
    /// literal, unless the operand is `literal ** x` (which the parser gem
    /// also reads as `-(literal ** x)`).
    fn sign_fold_for(&self, call: &ruby_prism::CallNode<'_>, name: &[u8]) -> Option<SignFold> {
        if !matches!(name, b"-@" | b"+@") || call.call_operator_loc().is_some() || call.arguments().is_some() || call.block().is_some() {
            return None;
        }
        let operator = range(&call.message_loc()?);
        if !matches!(self.text(operator), b"-" | b"+") {
            return None;
        }
        let receiver = call.receiver()?;
        let between = &self.tree.source[operator.end as usize..receiver.location().start() as usize];
        if between.is_empty() || !between.iter().all(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)) {
            return None;
        }
        if let Some(power) = receiver.as_call_node() {
            if power.name().as_slice() == b"**" && power.receiver().as_ref().is_some_and(is_numeric_literal) {
                return None;
            }
        }
        let literal_start = leftmost_numeric_literal(&receiver)?;
        Some(SignFold { literal_start, operator, negative: name == b"-@" })
    }

    /// Gives a numeric literal the pending [`SignFold`] when it is the
    /// literal the fold is waiting for.
    fn apply_sign_fold(&mut self, literal: NodeId) -> NodeId {
        let Some(fold) = self.sign_fold else { return literal };
        let expression = self.expr(literal).expect("numeric literals have a location");
        if expression.start != fold.literal_start {
            return literal;
        }
        self.sign_fold = None;
        let mut children = self.tree.children(literal).to_vec();
        if fold.negative {
            children[0] = negate_numeric(&children[0]);
        }
        let loc = Loc::expr(Some(fold.operator.join(expression)));
        self.tree.updated(literal, None, Some(children), Some(Some(loc)))
    }

    fn visit_call_node(&mut self, node: &Node<'_>, scope: Scope) -> NodeId {
        let call = node.as_call_node().unwrap();
        let name = call.name();
        let message = call.message_loc().map(|l| self.text(range(&l)).to_vec());
        let name = operator_method_name(name.as_slice(), message.as_deref());
        let name = name.as_slice();
        let mut arguments: Vec<Node<'_>> = call.arguments().map(|a| a.arguments().iter().collect()).unwrap_or_default();
        let mut block = call.block();
        if let Some(Node::BlockArgumentNode { .. }) = block {
            arguments.push(block.take().unwrap());
        }
        let block = block.map(|b| b.as_block_node().unwrap());
        if let Some(fold) = self.sign_fold_for(&call, name) {
            self.sign_fold = Some(fold);
            let operand = self.visit_req(&call.receiver().unwrap(), scope);
            assert!(self.sign_fold.take().is_none(), "unary sign was not folded into a numeric literal");
            return operand;
        }
        if call.call_operator_loc().is_none() {
            match name {
                b"!" => {
                    let receiver = self.visit(call.receiver(), scope);
                    let not = self.b_not_op(
                        range(&call.message_loc().unwrap()),
                        call.opening_loc().map(|l| range(&l)),
                        receiver,
                        call.closing_loc().map(|l| range(&l)),
                    );
                    return self.visit_block_opt(not, block, scope);
                }
                b"=~" => {
                    if let Some(Node::RegularExpressionNode { .. }) = call.receiver() {
                        let receiver = self.visit_req(&call.receiver().unwrap(), scope);
                        let arg = self.visit_req(&call.arguments().unwrap().arguments().iter().next().unwrap(), scope);
                        return self.b_match_op(receiver, arg);
                    }
                }
                b"[]" => {
                    let receiver = self.visit(call.receiver(), scope);
                    let args = self.visit_all(arguments, scope);
                    let index = self.b_index(b"[]", receiver, args, call.closing_loc().map(|l| range(&l)));
                    return self.visit_block_opt(index, block, scope);
                }
                b"[]=" => {
                    let message = call.message_loc().map(|l| self.text(range(&l)).to_vec());
                    if message.as_deref() != Some(b"[]=") && call.arguments().is_some() && block.is_none() && !call.is_safe_navigation() {
                        let mut index_args: Vec<Node<'_>> = call.arguments().unwrap().arguments().iter().collect();
                        let value = index_args.pop();
                        let receiver = self.visit(call.receiver(), scope);
                        let args = self.visit_all(index_args, scope);
                        let lhs = self.b_index(b"[]=", receiver, args, call.closing_loc().map(|l| range(&l)));
                        let value = self.visit(value, scope);
                        return self.b_assign(lhs, value);
                    }
                }
                _ => {}
            }
        }
        let message_loc = call.message_loc();
        let dot = call.call_operator_loc().map(|l| self.text(range(&l)).to_vec());
        let receiver = self.visit(call.receiver(), scope);
        let message_text = message_loc.as_ref().map(|l| self.text(range(l)).to_vec());
        let attribute_write = name.ends_with(b"=")
            && !message_text.as_deref().is_some_and(|m| m.ends_with(b"="))
            && call.arguments().is_some()
            && block.is_none();
        let result = if attribute_write {
            let selector = message_text.clone().unwrap();
            let lhs = self.b_attr_asgn(receiver, dot.as_deref(), (&selector, range(&message_loc.unwrap())));
            let last = call.arguments().unwrap().arguments().iter().last();
            let value = self.visit(last, scope);
            self.b_assign(lhs, value)
        } else {
            let args = self.visit_all(arguments, scope);
            let selector = message_loc.map(|l| range(&l));
            self.b_call_method(
                receiver,
                dot.as_deref(),
                selector.map(|r| (name, r)),
                call.opening_loc().map(|l| range(&l)),
                args,
                call.closing_loc().map(|l| range(&l)),
            )
        };
        self.visit_block_opt(result, block, scope)
    }

    fn visit_block_opt(&mut self, call: NodeId, block: Option<ruby_prism::BlockNode<'_>>, scope: Scope) -> NodeId {
        match block {
            Some(block) => self.visit_block(call, &block, scope),
            None => call,
        }
    }

    /// `procarg0?(parameters)`: exactly one required parameter.
    fn procarg0(parameters: &ruby_prism::ParametersNode<'_>) -> bool {
        parameters.requireds().len() == 1
            && parameters.optionals().is_empty()
            && parameters.rest().is_none()
            && parameters.posts().is_empty()
            && parameters.keywords().is_empty()
            && parameters.keyword_rest().is_none()
            && parameters.block().is_none()
    }

    fn visit_block(&mut self, call: NodeId, block: &ruby_prism::BlockNode<'_>, scope: Scope) -> NodeId {
        let args = match block.parameters() {
            None => Child::Node(self.b_args(None, Vec::new(), None)),
            Some(Node::NumberedParametersNode { .. }) => {
                let maximum = block.parameters().unwrap().as_numbered_parameters_node().unwrap().maximum();
                Child::Int(maximum.to_string().into())
            }
            Some(Node::ItParametersNode { .. }) => Child::Node(self.b_args(None, Vec::new(), None)),
            Some(parameters) => {
                let parameters = parameters.as_block_parameters_node().unwrap();
                let list = self.visit_block_parameters(&parameters, scope, true);
                Child::Node(self.b_args(
                    parameters.opening_loc().map(|l| range(&l)),
                    list,
                    parameters.closing_loc().map(|l| range(&l)),
                ))
            }
        };
        let body = self.visit(block.body(), scope);
        self.b_block(call, range(&block.opening_loc()), args, body, range(&block.closing_loc()))
    }

    fn visit_block_parameters(&mut self, parameters: &ruby_prism::BlockParametersNode<'_>, scope: Scope, procarg0: bool) -> Vec<NodeId> {
        let mut list = Vec::new();
        if let Some(params) = parameters.parameters() {
            if procarg0 && Self::procarg0(&params) {
                let parameter = params.requireds().iter().next().unwrap();
                let visited = if let Node::RequiredParameterNode { .. } = parameter {
                    self.visit_req(&parameter, scope)
                } else {
                    self.visit_req(&parameter, scope.destructure())
                };
                list.push(visited);
            } else {
                list.extend(self.visit_parameters(&params, scope));
            }
        }
        list.extend(self.visit_all(parameters.locals().iter(), scope));
        list
    }

    fn visit_parameters(&mut self, node: &ruby_prism::ParametersNode<'_>, scope: Scope) -> Vec<NodeId> {
        let mut params = Vec::new();
        for required in node.requireds().iter() {
            let scope = if matches!(required, Node::RequiredParameterNode { .. }) { scope } else { scope.destructure() };
            params.extend(self.visit_node(&required, scope));
        }
        params.extend(self.visit_all(node.optionals().iter(), scope));
        if let Some(rest) = node.rest() {
            if !matches!(rest, Node::ImplicitRestNode { .. }) {
                params.extend(self.visit_node(&rest, scope));
            }
        }
        for post in node.posts().iter() {
            let scope = if matches!(post, Node::RequiredParameterNode { .. }) { scope } else { scope.destructure() };
            params.extend(self.visit_node(&post, scope));
        }
        params.extend(self.visit_all(node.keywords().iter(), scope));
        if let Some(keyword_rest) = node.keyword_rest() {
            params.extend(self.visit_node(&keyword_rest, scope));
        }
        if let Some(block) = node.block() {
            params.extend(self.visit_node(&block, scope));
        }
        params
    }

    /// `find_forwarding(parameters)`: which anonymous parameters a method
    /// body may forward.
    fn find_forwarding(parameters: Option<&ruby_prism::ParametersNode<'_>>, scope: Scope) -> Scope {
        let mut scope = scope.without_forwarding();
        let Some(parameters) = parameters else { return scope };
        if let Some(Node::RestParameterNode { .. }) = parameters.rest() {
            if parameters.rest().unwrap().as_rest_parameter_node().unwrap().name().is_none() {
                scope.forward_rest = true;
            }
        }
        match parameters.keyword_rest() {
            Some(Node::KeywordRestParameterNode { .. }) => {
                if parameters.keyword_rest().unwrap().as_keyword_rest_parameter_node().unwrap().name().is_none() {
                    scope.forward_kwrest = true;
                }
            }
            Some(Node::ForwardingParameterNode { .. }) => {
                scope.forward_block = true;
                scope.forward_all = true;
            }
            _ => {}
        }
        if let Some(block) = parameters.block() {
            if block.as_block_parameter_node().is_some_and(|b| b.name().is_none()) {
                scope.forward_block = true;
            }
        }
        scope
    }

    fn visit_def_node(&mut self, node: &Node<'_>, scope: Scope) -> NodeId {
        let def = node.as_def_node().unwrap();
        let receiver = def.receiver().map(|receiver| match receiver.as_parentheses_node() {
            Some(parens) => self.visit(parens.body(), scope).expect("parenthesized definee"),
            None => self.visit_req(&receiver, scope),
        });
        let parameters = def.parameters();
        let list = match &parameters {
            Some(parameters) => self.visit_parameters(parameters, scope),
            None => Vec::new(),
        };
        let args = self.b_args(def.lparen_loc().map(|l| range(&l)), list, def.rparen_loc().map(|l| range(&l)));
        let body_scope = Self::find_forwarding(parameters.as_ref(), scope);
        let body = self.visit(def.body(), body_scope);
        let keyword = range(&def.def_keyword_loc());
        let name = operator_method_name(def.name().as_slice(), Some(self.text(range(&def.name_loc()))));
        let name_child = Child::sym_name(&name);
        let expression = match def.end_keyword_loc() {
            Some(end) => Some(keyword.join(range(&end))),
            None => Self::join_opt(Some(keyword), body.and_then(|b| self.expr(b))),
        };
        match receiver {
            Some(receiver) => self.n("defs", vec![Child::Node(receiver), name_child, Child::Node(args), Self::opt(body)], Loc::expr(expression)),
            None => self.n("def", vec![name_child, Child::Node(args), Self::opt(body)], Loc::expr(expression)),
        }
    }

    fn visit_if_node(&mut self, node: &Node<'_>, scope: Scope) -> NodeId {
        let if_node = node.as_if_node().unwrap();
        let predicate_node = if_node.predicate();
        match if_node.if_keyword_loc() {
            None => {
                let predicate = self.visit_req(&predicate_node, scope);
                let if_true = self.visit_statements(if_node.statements(), scope);
                let if_false = self.visit(if_node.subsequent(), scope);
                self.b_ternary(predicate, if_true, if_false)
            }
            Some(keyword) if keyword.start() == node.location().start() => {
                let predicate = self.visit_req(&predicate_node, scope);
                let then = match if_node.then_keyword_loc() {
                    Some(then) => Some(range(&then)),
                    None => {
                        let end = if_node
                            .statements()
                            .map(|s| s.location().start())
                            .or_else(|| if_node.subsequent().map(|s| s.location().start()))
                            .or_else(|| if_node.end_keyword_loc().map(|l| l.start()));
                        self.srange_semicolon(predicate_node.location().end(), end)
                    }
                };
                let if_true = self.visit_statements(if_node.statements(), scope);
                let subsequent = if_node.subsequent();
                let else_t = match &subsequent {
                    Some(Node::IfNode { .. }) => subsequent.as_ref().unwrap().as_if_node().unwrap().if_keyword_loc().map(|l| range(&l)),
                    Some(Node::ElseNode { .. }) => Some(range(&subsequent.as_ref().unwrap().as_else_node().unwrap().else_keyword_loc())),
                    _ => None,
                };
                let if_false = self.visit(subsequent, scope);
                let is_elsif = self.text(range(&keyword)) == b"elsif";
                let end = if is_elsif { None } else { if_node.end_keyword_loc().map(|l| range(&l)) };
                self.b_condition(range(&keyword), predicate, then, if_true, else_t, if_false, end)
            }
            Some(_) => {
                let if_true = self.visit_statements(if_node.statements(), scope);
                let if_false = self.visit(if_node.subsequent(), scope);
                let predicate = self.visit_req(&predicate_node, scope);
                self.b_condition_mod(if_true, if_false, predicate)
            }
        }
    }

    fn visit_unless_node(&mut self, node: &Node<'_>, scope: Scope) -> NodeId {
        let unless = node.as_unless_node().unwrap();
        let keyword = range(&unless.unless_keyword_loc());
        let predicate_node = unless.predicate();
        if keyword.start == node.location().start() {
            let predicate = self.visit_req(&predicate_node, scope);
            let then = match unless.then_keyword_loc() {
                Some(then) => Some(range(&then)),
                None => {
                    let end = unless
                        .statements()
                        .map(|s| s.location().start())
                        .or_else(|| unless.else_clause().map(|s| s.location().start()))
                        .or_else(|| unless.end_keyword_loc().map(|l| l.start()));
                    self.srange_semicolon(predicate_node.location().end(), end)
                }
            };
            let else_clause = unless.else_clause();
            let else_t = else_clause.as_ref().map(|e| range(&e.else_keyword_loc()));
            let if_true = self.visit_statements(else_clause.and_then(|e| e.statements()), scope);
            let if_false = self.visit_statements(unless.statements(), scope);
            self.b_condition(keyword, predicate, then, if_true, else_t, if_false, unless.end_keyword_loc().map(|l| range(&l)))
        } else {
            let if_true = self.visit_statements(unless.else_clause().and_then(|e| e.statements()), scope);
            let if_false = self.visit_statements(unless.statements(), scope);
            let predicate = self.visit_req(&predicate_node, scope);
            self.b_condition_mod(if_true, if_false, predicate)
        }
    }

    fn visit_in_node(&mut self, node: &Node<'_>, scope: Scope) -> NodeId {
        let in_node = node.as_in_node().unwrap();
        let pattern_node = in_node.pattern();
        let (pattern, guard) = match &pattern_node {
            Node::IfNode { .. } => {
                let guard_node = pattern_node.as_if_node().unwrap();
                let pattern = self.visit_statements(guard_node.statements(), scope.pattern(true));
                let keyword = range(&guard_node.if_keyword_loc().unwrap());
                let body = self.visit_req(&guard_node.predicate(), scope);
                let expression = Self::join_opt(Some(keyword), self.expr(body));
                (pattern, Some(self.n("if_guard", vec![Child::Node(body)], Loc::expr(expression))))
            }
            Node::UnlessNode { .. } => {
                let guard_node = pattern_node.as_unless_node().unwrap();
                let pattern = self.visit_statements(guard_node.statements(), scope.pattern(true));
                let keyword = range(&guard_node.unless_keyword_loc());
                let body = self.visit_req(&guard_node.predicate(), scope);
                let expression = Self::join_opt(Some(keyword), self.expr(body));
                (pattern, Some(self.n("unless_guard", vec![Child::Node(body)], Loc::expr(expression))))
            }
            _ => (self.visit_node(&pattern_node, scope.pattern(true)), None),
        };
        let body = self.visit_statements(in_node.statements(), scope);
        let keyword = range(&in_node.in_keyword_loc());
        let args = [pattern, guard, body];
        let compact: Vec<Option<NodeId>> = args.iter().filter(|id| id.is_some()).cloned().collect();
        let loc = self.keyword_map(keyword, &compact, None);
        self.n("in_pattern", vec![Self::opt(pattern), Self::opt(guard), Self::opt(body)], loc)
    }

    fn visit_index_write(&mut self, node: &Node<'_>, scope: Scope) -> NodeId {
        let (receiver, arguments, block, closing, operator, value) = if let Some(w) = node.as_index_operator_write_node() {
            (w.receiver(), w.arguments(), w.block(), w.closing_loc(), w.binary_operator_loc(), w.value())
        } else if let Some(w) = node.as_index_and_write_node() {
            (w.receiver(), w.arguments(), w.block(), w.closing_loc(), w.operator_loc(), w.value())
        } else {
            let w = node.as_index_or_write_node().unwrap();
            (w.receiver(), w.arguments(), w.block(), w.closing_loc(), w.operator_loc(), w.value())
        };
        let receiver = self.visit(receiver, scope);
        let mut args = self.visit_arguments(arguments, scope);
        if let Some(block) = block {
            args.extend(self.visit_node(&block.as_node(), scope));
        }
        let lhs = self.b_index(b"[]", receiver, args, Some(range(&closing)));
        let op = self.binary_operator(operator);
        let value = self.visit_req(&value, scope);
        self.b_op_assign(lhs, &op, value)
    }

    fn visit_lambda_node(&mut self, node: &Node<'_>, scope: Scope) -> NodeId {
        let lambda = node.as_lambda_node().unwrap();
        let call = self.n("lambda", Vec::new(), Loc::expr(Some(range(&lambda.operator_loc()))));
        let args = match lambda.parameters() {
            None => Child::Node(self.b_args(None, Vec::new(), None)),
            Some(Node::NumberedParametersNode { .. }) => {
                let maximum = lambda.parameters().unwrap().as_numbered_parameters_node().unwrap().maximum();
                Child::Int(maximum.to_string().into())
            }
            Some(Node::ItParametersNode { .. }) => Child::Node(self.b_args(None, Vec::new(), None)),
            Some(parameters) => {
                let parameters = parameters.as_block_parameters_node().unwrap();
                let list = self.visit_block_parameters(&parameters, scope, false);
                Child::Node(self.b_args(
                    parameters.opening_loc().map(|l| range(&l)),
                    list,
                    parameters.closing_loc().map(|l| range(&l)),
                ))
            }
        };
        let body = self.visit(lambda.body(), scope);
        self.b_block(call, range(&lambda.opening_loc()), args, body, range(&lambda.closing_loc()))
    }

    fn visit_multi_write_node(&mut self, node: &Node<'_>, scope: Scope) -> NodeId {
        let write = node.as_multi_write_node().unwrap();
        let mut elements: Vec<Node<'_>> = write.lefts().iter().collect();
        let rest = write.rest();
        if let Some(explicit_rest) = write.rest().filter(|rest| !matches!(rest, Node::ImplicitRestNode { .. })) {
            elements.push(explicit_rest);
        }
        elements.extend(write.rights().iter());
        if elements.len() == 1 && rest.is_none() {
            if let Some(inner) = elements[0].as_multi_target_node() {
                let mut inner_elements: Vec<Node<'_>> = inner.lefts().iter().collect();
                if let Some(inner_rest) = inner.rest() {
                    if !matches!(inner_rest, Node::ImplicitRestNode { .. }) {
                        inner_elements.push(inner_rest);
                    }
                }
                inner_elements.extend(inner.rights().iter());
                elements = inner_elements;
            }
        }
        let items = self.visit_all(elements, scope);
        let lhs = self.b_multi_lhs(write.lparen_loc().map(|l| range(&l)), items, write.rparen_loc().map(|l| range(&l)));
        let value = self.visit_req(&write.value(), scope);
        self.b_binary("masgn", lhs, value)
    }

    fn visit_string_node(&mut self, node: &Node<'_>, _scope: Scope) -> NodeId {
        let string = node.as_string_node().unwrap();
        let opening = string.opening_loc().map(|l| range(&l));
        let opening_text = opening.map(|r| self.text(r).to_vec());
        let content = range(&string.content_loc());
        if opening_text.as_deref().is_some_and(|t| t.starts_with(b"<<")) {
            let part = Part::Str { unescaped: string.unescaped().to_vec(), content, location: content };
            return self.visit_heredoc("dstr", opening.unwrap(), vec![part], range(&string.closing_loc().unwrap()), _scope);
        }
        if opening_text.as_deref() == Some(b"?") {
            let r = range(&node.location());
            return self.n("str", vec![Child::Str(string.unescaped().into())], Loc { expression: Some(r), begin: Some(Range::new(r.start, r.start + 1)), end: None, heredoc: false });
        }
        let closing = string.closing_loc().map(|l| range(&l));
        let begin_tok = opening.map(|r| (opening_text.clone().unwrap(), r));
        if opening_text.as_deref().is_some_and(|t| t.starts_with(b"%")) && string.unescaped().is_empty() {
            return self.b_string_compose(begin_tok.as_ref().map(|(t, r)| Tok { text: t, range: *r }), Vec::new(), closing);
        }
        let parts = if self.text(content).contains(&b'\n') {
            let escaped = self.text(content).to_vec();
            self.string_nodes_from_line_continuations(string.unescaped(), &escaped, content.start, opening_text.as_deref())
        } else {
            vec![self.b_string_internal(string.unescaped().to_vec(), content)]
        };
        self.b_string_compose(begin_tok.as_ref().map(|(t, r)| Tok { text: t, range: *r }), parts, closing)
    }

    fn visit_symbol_node(&mut self, node: &Node<'_>) -> NodeId {
        let symbol = node.as_symbol_node().unwrap();
        let r = range(&node.location());
        match (symbol.opening_loc(), symbol.closing_loc()) {
            (None, None) => self.n("sym", vec![Child::sym_name(symbol.unescaped())], Loc::expr(Some(r))),
            (Some(_), None) => self.n("sym", vec![Child::sym_name(symbol.unescaped())], Loc { expression: Some(r), begin: Some(Range::new(r.start, r.start + 1)), end: None, heredoc: false }),
            (opening, Some(closing)) => {
                let opening = opening.map(|l| range(&l));
                let opening_text = opening.map(|o| self.text(o).to_vec());
                let content = range(&symbol.content_loc());
                let parts = if content.start == content.end {
                    Vec::new()
                } else if self.text(content).contains(&b'\n') {
                    let escaped = self.text(content).to_vec();
                    self.string_nodes_from_line_continuations(symbol.unescaped(), &escaped, content.start, opening_text.as_deref())
                } else {
                    vec![self.b_string_internal(symbol.unescaped().to_vec(), content)]
                };
                self.b_symbol_compose(opening, parts, Some(range(&closing)))
            }
        }
    }

    fn string_nodes_from_interpolation(&mut self, parts: Vec<Node<'_>>, opening: Option<Vec<u8>>, scope: Scope) -> Vec<NodeId> {
        let mut out = Vec::new();
        let regex = opening.as_deref().is_some_and(|opening| opening == b"/" || opening.starts_with(b"%r"));
        for part in parts {
            if let Some(string) = part.as_string_node() {
                let content = range(&string.content_loc());
                let unescaped = match &opening {
                    Some(opening) if regex => regexp_value(self.text(content), opening),
                    _ => string.unescaped().to_vec(),
                };
                if self.text(content).contains(&b'\n') && string.opening_loc().is_none() {
                    let escaped = self.text(content).to_vec();
                    out.extend(self.string_nodes_from_line_continuations(&unescaped, &escaped, content.start, opening.as_deref()));
                    continue;
                }
                if regex {
                    out.push(self.b_string_internal(unescaped, content));
                    continue;
                }
            }
            out.extend(self.visit_node(&part, scope));
        }
        out
    }

    /// `string_nodes_from_line_continuations`: one `str` per source line
    /// (joining lines continued with a backslash), each with its own range.
    fn string_nodes_from_line_continuations(&mut self, unescaped: &[u8], escaped: &[u8], start_offset: u32, opening: Option<&[u8]>) -> Vec<NodeId> {
        let unescaped_lines = lines(unescaped);
        let escaped_lines = lines(escaped);
        let percent_array = starts_with_any(opening, &[b"%w", b"%W", b"%i", b"%I"]);
        let regex = opening == Some(b"/") || starts_with_any(opening, &[b"%r"]);
        let mut start_offset = start_offset;
        let mut out = Vec::new();
        let single_quoted = opening.is_some_and(|o| o.ends_with(b"'")) || starts_with_any(opening, &[b"%q", b"%s", b"%w", b"%i"]);
        if single_quoted {
            let mut current_length: u32 = 0;
            let mut current_line: Vec<u8> = Vec::new();
            let count = escaped_lines.len();
            for (index, escaped_line) in escaped_lines.iter().enumerate() {
                let unescaped_line = unescaped_lines.get(index).copied().unwrap_or(b"");
                current_length += escaped_line.len() as u32;
                current_line.extend_from_slice(unescaped_line);
                // escaped_line[/(\\)*\n$/, 1]: a backslash right before the newline.
                if percent_array && escaped_line.ends_with(b"\\\n") && index != count - 1 {
                    continue;
                }
                let node = self.b_string_internal(std::mem::take(&mut current_line), Range::new(start_offset, start_offset + current_length));
                out.push(node);
                start_offset += escaped_line.len() as u32;
                current_length = 0;
            }
            return out;
        }

        let mut escaped_lengths: Vec<u32> = Vec::new();
        let mut normalized_lengths: Vec<u32> = Vec::new();
        let mut do_next_tokens: Vec<bool> = Vec::new();
        // chunk_while { before ends with an odd number of backslashes before "\n" }
        let mut chunks: Vec<Vec<&[u8]>> = Vec::new();
        for line in &escaped_lines {
            let continues = chunks.last().and_then(|chunk| chunk.last()).is_some_and(|before| ends_with_odd_backslashes_newline(before));
            if continues {
                chunks.last_mut().unwrap().push(line);
            } else {
                chunks.push(vec![line]);
            }
        }
        for chunk in &chunks {
            escaped_lengths.push(chunk.iter().map(|line| line.len() as u32).sum());
            let unescaped_lines_count: usize = if regex {
                0
            } else {
                chunk.iter().map(|line| escaped_newline_count(line)).sum()
            };
            let extra = if percent_array { chunk.len() } else { 1 };
            let total = unescaped_lines_count + extra;
            normalized_lengths.extend(std::iter::repeat_n(0, total));
            *normalized_lengths.last_mut().unwrap() = chunk.iter().map(|line| line.len() as u32).sum();
            do_next_tokens.extend(std::iter::repeat_n(false, total));
            *do_next_tokens.last_mut().unwrap() = true;
        }
        let mut current_line: Vec<u8> = Vec::new();
        let mut current_normalized_length: u32 = 0;
        let mut emitted_count = 0;
        for (index, unescaped_line) in unescaped_lines.iter().enumerate() {
            current_line.extend_from_slice(unescaped_line);
            current_normalized_length += normalized_lengths.get(index).copied().unwrap_or(0);
            if do_next_tokens.get(index).copied().unwrap_or(false) {
                let node = self.b_string_internal(
                    std::mem::take(&mut current_line),
                    Range::new(start_offset, start_offset + current_normalized_length),
                );
                out.push(node);
                start_offset += escaped_lengths.get(emitted_count).copied().unwrap_or(0);
                current_normalized_length = 0;
                emitted_count += 1;
            }
        }
        out
    }

    /// The `str` nodes of one string part of a heredoc: one per source line
    /// when the part spans lines.
    fn heredoc_string_part(&mut self, unescaped: Vec<u8>, content: Range, start: u32, single_quoted: bool, opening: &[u8]) -> Vec<NodeId> {
        let unescaped = if single_quoted { unescape_backslashes(&unescaped) } else { unescaped };
        if self.text(content).contains(&b'\n') {
            let escaped = self.text(content).to_vec();
            self.string_nodes_from_line_continuations(&unescaped, &escaped, start, Some(opening))
        } else {
            vec![self.b_string_internal(unescaped, content)]
        }
    }

    /// `visit_heredoc`: the parts of a heredoc, with adjacent `str` parts on
    /// one line joined and empty ones dropped.
    fn visit_heredoc(&mut self, ty: &'static str, opening: Range, parts: Vec<Part<'_>>, closing: Range, scope: Scope) -> NodeId {
        let opening_text = self.text(opening).to_vec();
        let mut children: Vec<NodeId> = Vec::new();
        let mut indented = false;
        let first_is_string_node = match parts.first() {
            Some(Part::Str { .. }) => true,
            Some(Part::Node(first)) => first.as_string_node().is_some(),
            None => false,
        };
        if opening_text.starts_with(b"<<~") && !parts.is_empty() && !first_is_string_node {
            if let Part::Node(first) = &parts[0] {
                let location = range(&first.location());
                let line_start = self.tree.source[..location.start as usize].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1) as u32;
                let r = Range::new(line_start, location.end);
                let text = self.text(r).to_vec();
                children.push(self.b_string_internal(text, r));
                indented = true;
            }
        }
        // The parser gem's lexer reads `\\` in a single-quoted heredoc as an
        // escaped backslash; Ruby (and Prism) keep both characters.
        let single_quoted = opening_text.strip_prefix(b"<<").is_some_and(|rest| {
            let rest = rest.strip_prefix(b"-").or_else(|| rest.strip_prefix(b"~")).unwrap_or(rest);
            rest.starts_with(b"'")
        });
        for part in parts {
            let pushing: Vec<NodeId> = match part {
                Part::Str { unescaped, content, location } => {
                    self.heredoc_string_part(unescaped, content, location.start, single_quoted, &opening_text)
                }
                Part::Node(node) => match node.as_string_node() {
                    Some(string) if single_quoted || self.text(range(&string.content_loc())).contains(&b'\n') => {
                        let content = range(&string.content_loc());
                        let start = node.location().start();
                        self.heredoc_string_part(string.unescaped().to_vec(), content, start, single_quoted, &opening_text)
                    }
                    _ => self.visit_node(&node, scope).into_iter().collect(),
                },
            };
            for child in pushing {
                let is_str = self.ty(child) == "str";
                if is_str && self.str_value(child) == Some(b"") {
                    continue;
                }
                let last = children.last().copied();
                let mergeable = is_str
                    && last.is_some_and(|last| self.ty(last) == "str" && !self.str_value(last).unwrap_or_default().ends_with(b"\n"));
                if mergeable {
                    let appendee = last.unwrap();
                    let mut value = self.str_value(appendee).unwrap_or_default().to_vec();
                    value.extend_from_slice(self.str_value(child).unwrap_or_default());
                    let mut loc = *self.tree.loc(appendee).unwrap();
                    loc.expression = self.join_exprs(appendee, child);
                    let merged = self.tree.updated(appendee, Some("str"), Some(vec![Child::Str(value.into())]), Some(Some(loc)));
                    *children.last_mut().unwrap() = merged;
                } else {
                    children.push(child);
                }
            }
        }
        // The parser gem builds these nodes before dedenting their strings.
        let undedented: Vec<Option<Vec<u8>>> = if opening_text.starts_with(b"<<~") {
            children.iter().map(|child| self.undedented_value(*child)).collect()
        } else {
            Vec::new()
        };
        let closing_text = self.text(closing).to_vec();
        let trailing = closing_text.iter().rev().take_while(|b| matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')).count() as u32;
        let closing_t = Range::new(closing.start, closing.end - trailing);
        let begin = Tok { text: &opening_text, range: opening };
        let begin = Some(Tok { text: begin.text, range: begin.range });
        let composed = if ty == "xstr" {
            let opening_copy = opening_text.clone();
            self.b_xstring_compose(Some(Tok { text: &opening_copy, range: opening }), children.clone(), Some(closing_t))
        } else {
            let opening_copy = opening_text.clone();
            let _ = begin;
            self.b_string_compose(Some(Tok { text: &opening_copy, range: opening }), children.clone(), Some(closing_t))
        };
        for (child, value) in children.iter().zip(&undedented) {
            if let Some(value) = value {
                self.tree.nodes[child.0 as usize].hashed_value = Some(value.as_slice().into());
            }
        }
        if let ([_], [Some(value)]) = (children.as_slice(), undedented.as_slice()) {
            self.tree.nodes[composed.0 as usize].hashed_value = Some(value.as_slice().into());
        }
        if indented {
            let rest = Self::nodes(&children[1..]);
            self.tree.updated(composed, None, Some(rest), None)
        } else {
            composed
        }
    }

    /// A `<<~` heredoc `str`'s value before dedenting, when dedenting
    /// removed whitespace from its start: the whitespace its source line
    /// starts with, less what the value still starts with, then the value.
    fn undedented_value(&self, node: NodeId) -> Option<Vec<u8>> {
        if self.ty(node) != "str" {
            return None;
        }
        let value = self.str_value(node)?;
        let source = self.text(self.expr(node)?);
        let is_indentation = |byte: &u8| matches!(byte, b' ' | b'\t');
        let source_indentation = source.iter().take_while(|byte| is_indentation(byte)).count();
        let value_indentation = value.iter().take_while(|byte| is_indentation(byte)).count();
        if source_indentation <= value_indentation || !source[..source_indentation].ends_with(&value[..value_indentation]) {
            return None;
        }
        let mut original = source[..source_indentation - value_indentation].to_vec();
        original.extend_from_slice(value);
        Some(original)
    }
}

/// The target list a parenthesized target list consists of, as in
/// `((a, b))`.
fn sole_nested_multi_target<'pr>(target: &ruby_prism::MultiTargetNode<'pr>) -> Option<ruby_prism::MultiTargetNode<'pr>> {
    if target.rest().is_some() || target.rights().iter().next().is_some() {
        return None;
    }
    let mut lefts = target.lefts().iter();
    let only = lefts.next()?;
    if lefts.next().is_some() {
        return None;
    }
    only.as_multi_target_node()
}

fn is_numeric_literal(node: &Node<'_>) -> bool {
    matches!(node, Node::IntegerNode { .. } | Node::FloatNode { .. } | Node::RationalNode { .. } | Node::ImaginaryNode { .. })
}

/// The start of the numeric literal an expression begins with, following
/// call receivers (`1.abs.to_s` begins with `1`).
fn leftmost_numeric_literal(node: &Node<'_>) -> Option<u32> {
    if is_numeric_literal(node) {
        return Some(node.location().start());
    }
    let call = node.as_call_node()?;
    let receiver = call.receiver()?;
    if receiver.location().start() != node.location().start() {
        return None;
    }
    leftmost_numeric_literal(&receiver)
}

/// A numeric literal's value negated, in the literal's `to_s` form.
fn negate_numeric(value: &Child) -> Child {
    fn toggle_sign(text: &str) -> String {
        match text.strip_prefix('-') {
            Some(positive) => positive.to_string(),
            None => format!("-{text}"),
        }
    }
    match value {
        Child::Int(text) if &**text == "0" => value.clone(),
        Child::Int(text) => Child::Int(toggle_sign(text).into()),
        Child::Float(number) => Child::Float(-number),
        Child::Rational(text) if text.starts_with("0/") => value.clone(),
        Child::Rational(text) => Child::Rational(toggle_sign(text).into()),
        Child::Complex(text) => {
            // `0+X` or `0-X`: the real part is always 0, which stays 0.
            let (real, imaginary) = text.split_at(1);
            let (sign, magnitude) = imaginary.split_at(1);
            let integer_zero = magnitude == "0i" || magnitude.starts_with("0/");
            let sign = match (sign, integer_zero) {
                (_, true) => sign,
                ("+", false) => "-",
                _ => "+",
            };
            Child::Complex(format!("{real}{sign}{magnitude}").into())
        }
        other => panic!("not a numeric literal value: {other:?}"),
    }
}

/// Replaces each `\\` with `\`, left to right.
fn unescape_backslashes(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        out.push(text[index]);
        index += if text[index] == b'\\' && text.get(index + 1) == Some(&b'\\') { 2 } else { 1 };
    }
    out
}

/// A method name as the parser gem gives it: the token's text for `~@` and
/// `!@`, which Prism names `~` and `!`.
fn operator_method_name(name: &[u8], token: Option<&[u8]>) -> Vec<u8> {
    match token {
        Some(token @ (b"~@" | b"!@")) => token.to_vec(),
        _ => name.to_vec(),
    }
}

/// A regexp literal's string content as the parser gem's lexer builds it
/// (`extend_string_escaped`): escapes stay as written, except that an
/// escaped delimiter loses its backslash unless it is a regexp
/// metacharacter, a backslash-newline disappears, and `\c`, `\C-` and `\M-`
/// escapes become the bytes they denote. Prism writes those as `\xHH`.
fn regexp_value(content: &[u8], opening: &[u8]) -> Vec<u8> {
    const REGEXP_META_CHARACTERS: &[u8] = b"\\$()*+.<>?[]^{|}";
    let start_delimiter = *opening.last().unwrap_or(&b'/');
    let end_delimiter = match start_delimiter {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        other => other,
    };
    let mut out = Vec::with_capacity(content.len());
    let mut index = 0;
    while index < content.len() {
        let byte = content[index];
        if byte != b'\\' || index + 1 >= content.len() {
            out.push(byte);
            index += 1;
            continue;
        }
        let escaped = content[index + 1];
        if escaped == b'\\' || escaped == start_delimiter || escaped == end_delimiter {
            if REGEXP_META_CHARACTERS.contains(&escaped) {
                out.extend_from_slice(&[b'\\', escaped]);
            } else {
                out.push(escaped);
            }
            index += 2;
        } else if escaped == b'\n' {
            index += 2;
        } else if matches!(escaped, b'c' | b'C' | b'M') {
            let (value, next) = control_meta_escape(content, index);
            out.push(value);
            index = next;
        } else {
            out.extend_from_slice(&[b'\\', escaped]);
            index += 2;
        }
    }
    out
}

/// Reads the character at `index`, decoding `\cX`, `\C-X` and `\M-X`
/// (nested in any order) and simple escapes, and returns its byte and the
/// index after it.
fn control_meta_escape(content: &[u8], index: usize) -> (u8, usize) {
    let Some(&byte) = content.get(index) else { return (0, index) };
    if byte != b'\\' {
        return (byte, index + 1);
    }
    match (content.get(index + 1), content.get(index + 2)) {
        (Some(b'M'), Some(b'-')) => {
            let (value, next) = control_meta_escape(content, index + 3);
            (value | 0x80, next)
        }
        (Some(b'C'), Some(b'-')) => {
            let (value, next) = control_meta_escape(content, index + 3);
            (control(value), next)
        }
        (Some(b'c'), _) => {
            let (value, next) = control_meta_escape(content, index + 2);
            (control(value), next)
        }
        (Some(&escaped), _) => {
            let value = match escaped {
                b'n' => b'\n',
                b't' => b'\t',
                b'r' => b'\r',
                b'f' => 0x0c,
                b'v' => 0x0b,
                b'a' => 0x07,
                b'b' => 0x08,
                b'e' => 0x1b,
                b's' => b' ',
                other => other,
            };
            (value, index + 2)
        }
        (None, _) => (byte, index + 1),
    }
}

/// A control character: `\c?` is DEL, otherwise the low five bits (and the
/// meta bit).
fn control(value: u8) -> u8 {
    if value == b'?' {
        0x7f
    } else {
        value & 0x9f
    }
}

/// `before[/(\\*)\r?\n$/, 1]&.length&.odd?`
fn ends_with_odd_backslashes_newline(line: &[u8]) -> bool {
    let Some(rest) = line.strip_suffix(b"\n") else { return false };
    let rest = rest.strip_suffix(b"\r").unwrap_or(rest);
    let backslashes = rest.iter().rev().take_while(|b| **b == b'\\').count();
    backslashes % 2 == 1
}

/// The number of `\n` escapes in a line, less one when the line ends with
/// one (`string_nodes_from_line_continuations`).
fn escaped_newline_count(line: &[u8]) -> usize {
    // line.scan(/(\\*)n/).count { |(backslashes)| backslashes&.length&.odd? }
    let mut count = 0;
    let mut index = 0;
    while index < line.len() {
        // Find the next match of /(\\*)n/ starting at index (leftmost).
        let mut position = index;
        let mut found = None;
        while position < line.len() {
            let mut cursor = position;
            while cursor < line.len() && line[cursor] == b'\\' {
                cursor += 1;
            }
            if cursor < line.len() && line[cursor] == b'n' {
                found = Some((position, cursor));
                break;
            }
            position += 1;
        }
        let Some((start, n_index)) = found else { break };
        if (n_index - start) % 2 == 1 {
            count += 1;
        }
        index = n_index + 1;
    }
    // line.match?(/(?:\A|[^\\])(?:\\\\)*\\n\z/)
    if count > 0 && line.ends_with(b"\\n") {
        let before = &line[..line.len() - 2];
        let backslashes = before.iter().rev().take_while(|b| **b == b'\\').count();
        if backslashes % 2 == 0 {
            count -= 1;
        }
    }
    count
}

trait LocExt {
    fn with_expression(self, expression: Option<Range>) -> Self;
}

impl LocExt for Loc {
    fn with_expression(mut self, expression: Option<Range>) -> Self {
        self.expression = expression;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_text_formats_big_numbers() {
        assert_eq!(integer_text(false, &[0]), "0");
        assert_eq!(integer_text(true, &[5]), "-5");
        assert_eq!(integer_text(false, &[0, 1]), "4294967296");
        assert_eq!(integer_text(false, &[0x89e80000, 0x8ac72304]), "10000000000000000000");
    }

    #[test]
    fn escaped_newlines() {
        assert_eq!(escaped_newline_count(b"a\\nb\n"), 1);
        assert_eq!(escaped_newline_count(b"a\\\\nb\n"), 0);
        assert_eq!(escaped_newline_count(b"a\\n"), 0);
    }
}
