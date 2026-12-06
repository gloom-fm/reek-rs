//! Reek's `AST::SexpExtensions`: the methods Reek adds to nodes by type
//! (`name`, `full_name`, `parameters`, `condition`, `body_nodes`, ...).
//!
//! Reek gives each node type a class that includes the extension module
//! named after it (`SendNode` for `send`, `Op_AsgnNode` and `CSendNode`
//! alias `SendNode`, and so on). A method called on a node whose type has no
//! extension defining it raises `NoMethodError`, which Reek reports as
//! `Reek::Errors::IncomprehensibleSourceError`; those calls return
//! [`NoMethodError`] here.

use crate::ast::{Child, NodeId, Tree};

/// A method Reek called on a node that does not define it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoMethodError {
    pub method: &'static str,
    pub node_type: &'static str,
}

impl std::fmt::Display for NoMethodError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "undefined method '{}' for a {} node", self.method, self.node_type)
    }
}

/// What `#name` returns.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Name {
    /// A Symbol: method, argument and variable names.
    Symbol(String),
    /// A String: constant and module names, `'lambda'`, and the `to_s`
    /// (s-expression) of nodes without a `name` of their own.
    String(String),
    Nil,
}

impl Name {
    /// `to_s`.
    pub fn to_s(&self) -> &str {
        match self {
            Name::Symbol(name) | Name::String(name) => name,
            Name::Nil => "",
        }
    }

    /// `== :symbol`.
    pub fn is_symbol(&self, symbol: &str) -> bool {
        matches!(self, Name::Symbol(name) if name == symbol)
    }

    fn symbol(bytes: &[u8]) -> Name {
        Name::Symbol(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// Node types whose extension includes `ArgNodeBase`.
const ARGUMENT_TYPES: [&str; 11] = [
    "arg", "kwarg", "optarg", "kwoptarg", "blockarg", "restarg", "kwrestarg", "shadowarg", "forward_args",
    "forward_arg", "kwnilarg",
];

/// Variable node types whose `name` is their first child
/// (`VariableBase` and its aliases).
const VARIABLE_TYPES: [&str; 8] = ["cvar", "ivar", "ivasgn", "lvar", "gvar", "lvasgn", "cvasgn", "cvdecl"];

impl Tree {
    /// The symbol child at `index`, as text.
    pub fn symbol_child(&self, id: NodeId, index: usize) -> Option<String> {
        self.children(id).get(index).and_then(Child::sym).map(|name| String::from_utf8_lossy(name).into_owned())
    }

    /// `node.name`.
    pub fn name(&self, id: NodeId) -> Name {
        let ty = self.ty(id);
        let first_symbol_or_nil = || match self.children(id).first() {
            Some(Child::Sym(name)) => Name::symbol(name),
            _ => Name::Nil,
        };
        match ty {
            _ if ARGUMENT_TYPES.contains(&ty) || VARIABLE_TYPES.contains(&ty) || ty == "sym" => first_symbol_or_nil(),
            "const" => Name::String(self.const_name(id)),
            "lambda" => Name::String("lambda".to_string()),
            "def" => first_symbol_or_nil(),
            "defs" | "send" | "op_asgn" | "csend" => match self.children(id).get(1) {
                Some(Child::Sym(name)) => Name::symbol(name),
                _ => Name::Nil,
            },
            "module" | "class" => Name::String(self.module_name(id)),
            "casgn" => Name::String(self.symbol_child(id, 1).unwrap_or_default()),
            "self" => Name::Symbol("self".to_string()),
            "super" | "zsuper" => Name::Symbol("super".to_string()),
            _ => Name::String(self.to_sexp(id)),
        }
    }

    /// `ConstNode#name`: `namespace::simple_name`, the namespace as written.
    fn const_name(&self, id: NodeId) -> String {
        let simple_name = self.symbol_child(id, 1).unwrap_or_default();
        match self.child_node(id, 0) {
            Some(namespace) => format!("{}::{simple_name}", String::from_utf8_lossy(&self.format_to_ruby(namespace))),
            None => simple_name,
        }
    }

    /// `ModuleNodeBase#name`: the constant as written.
    fn module_name(&self, id: NodeId) -> String {
        let constant = self.child_node(id, 0).expect("a module has a name");
        String::from_utf8_lossy(&self.format_to_ruby(constant)).into_owned()
    }

    /// `ConstNode#simple_name`: the last child, a Symbol.
    pub fn const_simple_name(&self, id: NodeId) -> Option<String> {
        self.symbol_child(id, 1)
    }

    /// `ConstantDefiningNodeBase#simple_name`: the name after the last `::`.
    pub fn module_simple_name(&self, id: NodeId) -> String {
        let name = self.name(id);
        name.to_s().rsplit("::").next().unwrap_or_default().to_string()
    }

    /// `node.full_name(outer)`.
    pub fn full_name(&self, id: NodeId, outer: &str) -> Result<String, NoMethodError> {
        let ty = self.ty(id);
        match ty {
            "def" => {
                let name = self.name(id);
                Ok([outer, name.to_s()].iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join("#"))
            }
            "defs" => {
                let prefix = if outer.is_empty() { String::new() } else { format!("{outer}#") };
                let receiver = self.child_node(id, 0).expect("defs has a receiver");
                Ok(format!("{prefix}{}.{}", self.name(receiver).to_s(), self.name(id).to_s()))
            }
            "module" | "class" | "casgn" => {
                let name = self.name(id);
                Ok([outer, name.to_s()].iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join("::"))
            }
            "sym" => Ok(format!("{outer}#{}", self.name(id).to_s())),
            _ => Err(NoMethodError { method: "full_name", node_type: ty }),
        }
    }

    // ------------------------------------------------------------------
    // Arguments

    /// `components`: argument nodes, with `args` and `mlhs` flattened.
    pub fn components(&self, id: NodeId) -> Result<Vec<NodeId>, NoMethodError> {
        let ty = self.ty(id);
        if ty == "args" || ty == "mlhs" {
            let mut out = Vec::new();
            for child in self.children(id) {
                match child.node() {
                    Some(child) => out.extend(self.components(child)?),
                    None => return Err(NoMethodError { method: "components", node_type: "non-node child" }),
                }
            }
            Ok(out)
        } else if ARGUMENT_TYPES.contains(&ty) {
            Ok(vec![id])
        } else {
            Err(NoMethodError { method: "components", node_type: ty })
        }
    }

    /// `block?`: a `&block` parameter.
    pub fn is_block_parameter(&self, id: NodeId) -> bool {
        self.ty(id) == "blockarg"
    }

    /// `optional_argument?`.
    pub fn is_optional_argument(&self, id: NodeId) -> bool {
        matches!(self.ty(id), "optarg" | "kwoptarg")
    }

    /// `anonymous_splat?`.
    pub fn is_anonymous_splat(&self, id: NodeId) -> bool {
        match self.ty(id) {
            "restarg" | "kwrestarg" => self.name(id) == Name::Nil,
            "forward_args" | "forward_arg" | "kwnilarg" => true,
            _ => false,
        }
    }

    /// `marked_unused?`: the name starts with `_`.
    pub fn is_marked_unused(&self, id: NodeId) -> bool {
        self.name(id).to_s().starts_with('_')
    }

    /// The argument list of a `def` or `defs`.
    pub fn argslist(&self, id: NodeId) -> NodeId {
        let index = if self.ty(id) == "defs" { 2 } else { 1 };
        self.child_node(id, index).expect("a method has an argument list")
    }

    /// The body of a `def` or `defs`.
    pub fn method_body(&self, id: NodeId) -> Option<NodeId> {
        let index = if self.ty(id) == "defs" { 3 } else { 2 };
        self.child_node(id, index)
    }

    /// `MethodNodeBase#parameters`.
    pub fn parameters(&self, id: NodeId) -> Result<Vec<NodeId>, NoMethodError> {
        self.components(self.argslist(id))
    }

    /// `MethodNodeBase#arguments`: the parameters except a `&block`.
    pub fn arguments(&self, id: NodeId) -> Result<Vec<NodeId>, NoMethodError> {
        Ok(self.parameters(id)?.into_iter().filter(|parameter| !self.is_block_parameter(*parameter)).collect())
    }

    /// `MethodNodeBase#arg_names`.
    pub fn arg_names(&self, id: NodeId) -> Result<Vec<Name>, NoMethodError> {
        Ok(self.arguments(id)?.into_iter().map(|argument| self.name(argument)).collect())
    }

    /// `MethodNodeBase#parameter_names`.
    pub fn parameter_names(&self, id: NodeId) -> Result<Vec<Name>, NoMethodError> {
        Ok(self.parameters(id)?.into_iter().map(|parameter| self.name(parameter)).collect())
    }

    /// `BlockNode#without_block_arguments?`.
    pub fn is_block_without_arguments(&self, id: NodeId) -> Result<bool, NoMethodError> {
        let args = self.child_node(id, 1).expect("a block has arguments");
        Ok(self.components(args)?.is_empty())
    }

    // ------------------------------------------------------------------
    // Conditionals

    /// `node.condition`: the first child of `if`, `case`, `and` and `or`;
    /// `nil` for every other node.
    pub fn condition(&self, id: NodeId) -> Option<NodeId> {
        match self.ty(id) {
            "if" | "case" | "and" | "or" => self.child_node(id, 0),
            _ => None,
        }
    }

    /// `node.body_nodes(types, ignoring)`.
    pub fn body_nodes(&self, id: NodeId, types: &[&str], ignoring: &[&str]) -> Result<Vec<NodeId>, NoMethodError> {
        let both: Vec<&str> = union(ignoring, types);
        match self.ty(id) {
            "if" => Ok(self
                .children(id)
                .iter()
                .skip(1)
                .filter_map(Child::node)
                .filter(|child| !ignoring.contains(&self.ty(*child)))
                .flat_map(|child| self.each_node(child, types, &both))
                .collect()),
            "case" => Ok(self
                .children(id)
                .iter()
                .skip(1)
                .filter_map(Child::node)
                .flat_map(|child| self.each_node(child, types, &both))
                .collect()),
            "and" | "or" => {
                let right = self.child_node(id, 1).expect("a logical operator has two operands");
                Ok(self.each_node(right, types, &both))
            }
            "def" | "defs" => {
                let Some(body) = self.method_body(id) else { return Ok(Vec::new()) };
                if ignoring.contains(&self.ty(body)) {
                    return Ok(Vec::new());
                }
                Ok(self.each_node(body, types, &both))
            }
            ty => Err(NoMethodError { method: "body_nodes", node_type: ty }),
        }
    }

    /// `node.statements`: a `begin`'s children, otherwise the node itself.
    pub fn statements(&self, id: NodeId) -> Vec<NodeId> {
        if self.ty(id) == "begin" {
            self.child_nodes(id).collect()
        } else {
            vec![id]
        }
    }

    // ------------------------------------------------------------------
    // Sends

    /// `SendNode#receiver`.
    pub fn receiver(&self, id: NodeId) -> Option<NodeId> {
        self.child_node(id, 0)
    }

    /// `SendNode#args`: the children after the method name.
    pub fn send_args(&self, id: NodeId) -> &[Child] {
        let children = self.children(id);
        if children.len() > 2 { &children[2..] } else { &[] }
    }

    /// `SendNode#object_creation_call?`: a call to `new`.
    pub fn is_object_creation_call(&self, id: NodeId) -> bool {
        self.name(id).is_symbol("new")
    }

    /// `SendNode#module_creation_call?`: `Class.new`, `Struct.new` or
    /// `Data.define`.
    pub fn is_module_creation_call(&self, id: NodeId) -> bool {
        let receiver_simple_name = self
            .receiver(id)
            .filter(|receiver| self.ty(*receiver) == "const")
            .and_then(|receiver| self.const_simple_name(receiver));
        let Some(receiver_simple_name) = receiver_simple_name else { return false };
        let name = self.name(id);
        (name.is_symbol("new") && matches!(receiver_simple_name.as_str(), "Class" | "Struct"))
            || (name.is_symbol("define") && receiver_simple_name == "Data")
    }

    /// `SendNode#attribute_writer?`: `attr_writer`, `attr_accessor`, or
    /// `attr` with a final `true` argument.
    pub fn is_attribute_writer(&self, id: NodeId) -> bool {
        let name = self.name(id);
        if name.is_symbol("attr_writer") || name.is_symbol("attr_accessor") {
            return true;
        }
        name.is_symbol("attr")
            && self.send_args(id).last().and_then(Child::node).is_some_and(|last| self.ty(last) == "true")
    }

    // ------------------------------------------------------------------
    // Modules

    /// `CasgnNode#defines_module?`.
    pub fn defines_module(&self, id: NodeId) -> bool {
        self.constant_definition(id).is_some_and(|call| self.is_module_creation_call(call))
    }

    /// `CasgnNode#constant_definition`: the `send` the constant is
    /// assigned, directly or as a block's call.
    fn constant_definition(&self, id: NodeId) -> Option<NodeId> {
        let value = self.child_node(id, 2)?;
        match self.ty(value) {
            "block" => self.child_node(value, 0).filter(|call| self.ty(*call) == "send"),
            "send" => Some(value),
            _ => None,
        }
    }

    /// `superclass` of a `class`, or of a `casgn` defining a module with
    /// `Class.new(superclass)`.
    pub fn superclass(&self, id: NodeId) -> Option<NodeId> {
        match self.ty(id) {
            "class" => self.child_node(id, 1),
            "casgn" => {
                if !self.defines_module(id) {
                    return None;
                }
                let definition = self.constant_definition(id)?;
                let receiver = self.receiver(definition)?;
                if self.name(receiver) == Name::String("Class".to_string()) {
                    self.send_args(definition).first().and_then(Child::node)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// `ModuleNodeBase#direct_children`: the statements of the body.
    pub fn direct_children(&self, id: NodeId) -> Vec<NodeId> {
        match self.children(id).last().and_then(Child::node) {
            Some(contents) => self.statements(contents),
            None => Vec::new(),
        }
    }

    // ------------------------------------------------------------------
    // Methods

    /// `depends_on_instance?`: a `def` that refers to `self`, `super`, an
    /// instance variable, or calls a method without a receiver; never a
    /// `defs`.
    pub fn depends_on_instance(&self, id: NodeId) -> bool {
        if self.ty(id) == "defs" {
            return false;
        }
        let explicit = self.each_node(id, &["self", "super", "zsuper", "ivar", "ivasgn"], &[]);
        !explicit.is_empty() || self.each_node(id, &["send"], &[]).iter().any(|send| self.receiver(*send).is_none())
    }

    /// `full_comment`: the attached comments' text, one per line.
    pub fn full_comment(&self, id: NodeId) -> String {
        let texts: Vec<String> = self
            .node(id)
            .comments
            .iter()
            .map(|index| String::from_utf8_lossy(&self.comments[*index].text).into_owned())
            .collect();
        texts.join("\n")
    }

    /// `leading_comment`: the attached comments on lines before the node.
    pub fn leading_comment(&self, id: NodeId) -> String {
        let line = self.line(id).expect("a commented node has a location");
        let texts: Vec<String> = self
            .node(id)
            .comments
            .iter()
            .map(|index| &self.comments[*index])
            .filter(|comment| self.line_for(comment.range.start) < line)
            .map(|comment| String::from_utf8_lossy(&comment.text).into_owned())
            .collect();
        texts.join("\n")
    }
}

/// `a | b` for arrays of types.
pub fn union<'a>(a: &[&'a str], b: &[&'a str]) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::with_capacity(a.len() + b.len());
    for ty in a.iter().chain(b) {
        if !out.contains(ty) {
            out.push(ty);
        }
    }
    out
}
