//! Reek's code contexts (`Reek::Context::*`) and `ContextBuilder`.
//!
//! The builder walks the tree once and builds a tree of contexts: the root,
//! modules and classes, methods, attributes, and the calls made in methods.
//! Detectors examine each context (`context_tree.each`, parents before
//! children) whose type they list.
//!
//! Contexts live in an arena ([`ContextTree`]) and refer to each other by
//! [`ContextId`]. Reek's context classes become [`ContextKind`]; the methods
//! a class overrides become `match`es on the kind.

use std::cell::RefCell;

use indexmap::IndexMap;

use crate::ast::{Child, NodeId, Tree};
use crate::code_comment::{self, CodeCommentError, CommentLocation, DetectorOptions};
use crate::node::{Name, NoMethodError};
use crate::ruby_regexp::RubyRegexp;
use crate::yaml::Value;

/// A context in a [`ContextTree`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContextId(pub usize);

/// Reek's context classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextKind {
    /// `RootContext`: the whole file.
    Root,
    /// `ModuleContext`: a `module`, a `class`, or a constant assigned
    /// `Class.new`, `Struct.new` or `Data.define`.
    Module,
    /// `GhostContext`: `class << self`. It is not part of the tree; what is
    /// defined in it is added to the enclosing context as well.
    Ghost,
    /// `RefinementContext`: a `refine` block.
    Refinement,
    /// `MethodContext`: a `def`.
    Method,
    /// `SingletonMethodContext`: a `defs`, or a `def` in `class << self`.
    SingletonMethod,
    /// `AttributeContext`: an argument of `attr_writer`, `attr_accessor` or
    /// `attr ..., true`.
    Attribute,
    /// `SingletonAttributeContext`: an attribute in `class << self`.
    SingletonAttribute,
    /// `SendContext`: a call made in a method.
    Send,
}

impl ContextKind {
    /// `is_a?(Context::ModuleContext)`.
    pub fn is_module_context(self) -> bool {
        matches!(self, ContextKind::Module | ContextKind::Ghost | ContextKind::Refinement)
    }

    /// `is_a?(Context::MethodContext)`.
    pub fn is_method_context(self) -> bool {
        matches!(self, ContextKind::Method | ContextKind::SingletonMethod)
    }

    fn is_attribute_context(self) -> bool {
        matches!(self, ContextKind::Attribute | ContextKind::SingletonAttribute)
    }
}

/// A method's or attribute's visibility, as `VisibilityTracker` sets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Public,
    Private,
    Protected,
    ModuleFunction,
}

impl Visibility {
    /// `VISIBILITY_MODIFIERS`: the methods that change visibility.
    fn from_modifier(name: &Name) -> Option<Visibility> {
        match name {
            Name::Symbol(name) => match name.as_str() {
                "private" => Some(Visibility::Private),
                "public" => Some(Visibility::Public),
                "protected" => Some(Visibility::Protected),
                "module_function" => Some(Visibility::ModuleFunction),
                _ => None,
            },
            _ => None,
        }
    }

    /// `VISIBILITY_MAP`: the class method modifiers.
    fn from_class_method_modifier(name: &Name) -> Option<Visibility> {
        match name {
            Name::Symbol(name) => match name.as_str() {
                "public_class_method" => Some(Visibility::Public),
                "private_class_method" => Some(Visibility::Private),
                _ => None,
            },
            _ => None,
        }
    }
}

/// `AST::ObjectRefs`: the lines each receiver is referred to on, by name
/// (`self` for calls without a receiver, `self`, `super` and instance
/// variables).
#[derive(Clone, Debug, Default)]
pub struct ObjectRefs {
    refs: IndexMap<String, Vec<Option<usize>>>,
}

impl ObjectRefs {
    fn record_reference(&mut self, name: &str, line: Option<usize>) {
        self.refs.entry(name.to_string()).or_default().push(line);
    }

    /// `most_popular`: the names referred to most, in first-reference order.
    pub fn most_popular(&self) -> IndexMap<&str, &[Option<usize>]> {
        let max = self.refs.values().map(Vec::len).max();
        self.refs
            .iter()
            .filter(|(_, lines)| Some(lines.len()) == max)
            .map(|(name, lines)| (name.as_str(), lines.as_slice()))
            .collect()
    }

    /// `references_to(name)`.
    pub fn references_to(&self, name: &str) -> &[Option<usize>] {
        self.refs.get(name).map_or(&[], Vec::as_slice)
    }

    /// `self_is_max?`.
    pub fn self_is_max(&self) -> bool {
        self.refs.is_empty() || self.most_popular().contains_key("self")
    }
}

/// One context.
#[derive(Debug)]
pub struct Context {
    pub kind: ContextKind,
    pub exp: NodeId,
    pub parent: Option<ContextId>,
    pub children: Vec<ContextId>,
    /// `StatementCounter#value`. A ghost context counts in its parent.
    statement_count: i64,
    pub refs: ObjectRefs,
    /// Methods' and attributes' `visibility`.
    pub visibility: Visibility,
    /// `VisibilityTracker#tracked_visibility` of module contexts.
    tracked_visibility: Visibility,
    /// A method's `parent_exp`: the node containing the `def`.
    parent_exp: Option<NodeId>,
    /// An attribute's `send_expression`: the `attr_writer` call.
    send_expression: Option<NodeId>,
    /// `configuration_via_code_commment`, read when first needed.
    comment_config: RefCell<Option<IndexMap<String, DetectorOptions>>>,
}

/// Why examining a context failed.
#[derive(Clone, Debug, PartialEq)]
pub enum ContextError {
    /// A `Reek::Errors::BaseError` subclass, raised as is.
    Reek { class: &'static str, message: String },
    /// Any other `StandardError`, which the examiner reports as
    /// `Reek::Errors::IncomprehensibleSourceError`.
    Unexpected(String),
}

impl From<NoMethodError> for ContextError {
    fn from(error: NoMethodError) -> Self {
        ContextError::Unexpected(error.to_string())
    }
}

impl From<CodeCommentError> for ContextError {
    fn from(error: CodeCommentError) -> Self {
        match error {
            CodeCommentError::Reek { class, message } => ContextError::Reek { class, message },
            CodeCommentError::Unexpected(cause) => ContextError::Unexpected(cause),
        }
    }
}

/// The contexts of a file (`ContextBuilder#context_tree`).
#[derive(Debug)]
pub struct ContextTree<'tree> {
    pub tree: &'tree Tree,
    /// The file's origin: the `source` of every node.
    pub origin: &'tree str,
    pub contexts: Vec<Context>,
}

/// The root context's id.
pub const ROOT: ContextId = ContextId(0);

impl<'tree> ContextTree<'tree> {
    /// `ContextBuilder.new(syntax_tree).context_tree`.
    pub fn build(tree: &'tree Tree, root: NodeId, origin: &'tree str) -> Result<Self, ContextError> {
        let mut builder = ContextBuilder {
            contexts: ContextTree { tree, origin, contexts: Vec::new() },
            current_context: ROOT,
        };
        builder.contexts.new_context(ContextKind::Root, root);
        builder.build(root, None)?;
        Ok(builder.contexts)
    }

    pub fn context(&self, id: ContextId) -> &Context {
        &self.contexts[id.0]
    }

    /// `each`: the root, then each child's contexts in turn.
    pub fn each(&self) -> Vec<ContextId> {
        let mut out = Vec::with_capacity(self.contexts.len());
        self.collect_each(ROOT, &mut out);
        out
    }

    fn collect_each(&self, id: ContextId, out: &mut Vec<ContextId>) {
        out.push(id);
        for child in &self.context(id).children {
            self.collect_each(*child, out);
        }
    }

    // ------------------------------------------------------------------
    // Building

    fn new_context(&mut self, kind: ContextKind, exp: NodeId) -> ContextId {
        let id = ContextId(self.contexts.len());
        self.contexts.push(Context {
            kind,
            exp,
            parent: None,
            children: Vec::new(),
            statement_count: 0,
            refs: ObjectRefs::default(),
            visibility: Visibility::Public,
            tracked_visibility: Visibility::Public,
            parent_exp: None,
            send_expression: None,
            comment_config: RefCell::new(None),
        });
        id
    }

    /// `register_with_parent(parent)`: a ghost context only remembers its
    /// parent; other contexts are appended to it.
    fn register_with_parent(&mut self, child: ContextId, parent: ContextId) -> Result<(), ContextError> {
        let parent = if self.context(child).kind == ContextKind::Ghost {
            parent
        } else {
            self.append_child_context(parent, child)?
        };
        self.contexts[child.0].parent = Some(parent);
        Ok(())
    }

    /// `append_child_context(child)`: adds the child and returns its parent.
    /// A module context first applies its tracked visibility to the child;
    /// a ghost context appends the child to its own parent first, and that
    /// parent becomes the child's parent.
    fn append_child_context(&mut self, context: ContextId, child: ContextId) -> Result<ContextId, ContextError> {
        let kind = self.context(context).kind;
        let real_parent = if kind == ContextKind::Ghost {
            let parent = self.context(context).parent.expect("a ghost context has a parent");
            Some(self.append_child_context(parent, child)?)
        } else {
            None
        };
        if kind.is_module_context() {
            let tracked_visibility = self.context(context).tracked_visibility;
            self.apply_current_visibility(child, tracked_visibility);
        }
        self.contexts[context.0].children.push(child);
        Ok(real_parent.unwrap_or(context))
    }

    /// `apply_current_visibility`: methods and attributes take the tracked
    /// visibility; singleton methods only when written as `def` (in
    /// `class << self`).
    fn apply_current_visibility(&mut self, context: ContextId, visibility: Visibility) {
        let applies = match self.context(context).kind {
            ContextKind::Method | ContextKind::Attribute | ContextKind::SingletonAttribute => true,
            ContextKind::SingletonMethod => self.tree.ty(self.context(context).exp) == "def",
            _ => false,
        };
        if applies {
            self.contexts[context.0].visibility = visibility;
        }
    }

    /// The context whose `statement_counter` a context uses: ghost contexts
    /// use their parent's.
    fn statement_counter_owner(&self, context: ContextId) -> ContextId {
        let mut owner = context;
        while self.context(owner).kind == ContextKind::Ghost {
            owner = self.context(owner).parent.expect("a ghost context has a parent");
        }
        owner
    }

    /// `record_call_to(exp)`: a call on a local variable records the
    /// variable (unless the call is `new`); a call on `self` or without a
    /// receiver records `self`.
    fn record_call_to(&mut self, context: ContextId, exp: NodeId) {
        let tree = self.tree;
        let line = tree.line(exp);
        match tree.receiver(exp) {
            Some(receiver) => match tree.ty(receiver) {
                "lvar" | "lvasgn" => {
                    if !tree.is_object_creation_call(exp) {
                        let name = tree.name(receiver);
                        self.contexts[context.0].refs.record_reference(name.to_s(), line);
                    }
                }
                "self" => self.contexts[context.0].refs.record_reference("self", line),
                _ => {}
            },
            None => self.contexts[context.0].refs.record_reference("self", line),
        }
    }

    /// `record_use_of_self`: ghost contexts record in their parent.
    fn record_use_of_self(&mut self, context: ContextId) {
        let owner = self.statement_counter_owner(context);
        self.contexts[owner.0].refs.record_reference("self", None);
    }

    /// `track_visibility(visibility, names)` of a module context.
    fn track_visibility(&mut self, context: ContextId, visibility: &Name, names: &[Child]) -> Result<(), ContextError> {
        if self.context(context).kind == ContextKind::Ghost {
            let children = self.context(context).children.clone();
            return self.track_visibility_of(context, &children, Visibility::from_modifier(visibility), names);
        }
        let instance_method_children = self.children_where(context, |kind| self.is_instance_method(kind));
        self.track_visibility_of(context, &instance_method_children, Visibility::from_modifier(visibility), names)?;
        // `track_singleton_visibility`
        if names.is_empty() {
            return Ok(());
        }
        let Some(visibility) = Visibility::from_class_method_modifier(visibility) else { return Ok(()) };
        let singleton_method_children = self.children_where(context, |kind| kind == ContextKind::SingletonMethod);
        self.track_visibility_of(context, &singleton_method_children, Some(visibility), names)
    }

    fn children_where(&self, context: ContextId, predicate: impl Fn(ContextKind) -> bool) -> Vec<ContextId> {
        let children = &self.context(context).children;
        children.iter().copied().filter(|child| predicate(self.context(*child).kind)).collect()
    }

    /// `instance_method?`.
    fn is_instance_method(&self, kind: ContextKind) -> bool {
        matches!(kind, ContextKind::Method | ContextKind::Attribute)
    }

    /// `VisibilityTracker#track_visibility`: with names, sets the visibility
    /// of the named children; without, sets the visibility of what follows.
    fn track_visibility_of(
        &mut self,
        context: ContextId,
        children: &[ContextId],
        visibility: Option<Visibility>,
        names: &[Child],
    ) -> Result<(), ContextError> {
        let Some(visibility) = visibility else { return Ok(()) };
        if !names.iter().any(|name| !name.is_nil()) {
            self.contexts[context.0].tracked_visibility = visibility;
            return Ok(());
        }
        for child in children {
            let name = self.tree.name(self.context(*child).exp);
            if !names.iter().any(|candidate| name_equals(&name, candidate)) {
                continue;
            }
            let kind = self.context(*child).kind;
            if !(kind.is_method_context() || kind.is_attribute_context()) {
                return Err(ContextError::Unexpected(format!("undefined method 'visibility=' for a {kind:?} context")));
            }
            self.contexts[child.0].visibility = visibility;
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Reading

    /// `type`: `:root` for the root context, otherwise the node's type.
    pub fn ty(&self, context: ContextId) -> &'static str {
        match self.context(context).kind {
            ContextKind::Root => "root",
            _ => self.tree.ty(self.context(context).exp),
        }
    }

    /// `name`: the node's name.
    pub fn name(&self, context: ContextId) -> Name {
        self.tree.name(self.context(context).exp)
    }

    /// `number_of_statements`.
    pub fn number_of_statements(&self, context: ContextId) -> i64 {
        self.context(self.statement_counter_owner(context)).statement_count
    }

    /// `full_name`: the node's full name within its parent's; `''` for the
    /// root, and a refinement's is the name of the refined class.
    pub fn full_name(&self, context: ContextId) -> Result<String, ContextError> {
        let data = self.context(context);
        match data.kind {
            ContextKind::Root => Ok(String::new()),
            ContextKind::Refinement => {
                let call = self.tree.child_node(data.exp, 0).expect("a block has a call");
                match self.tree.send_args(call).first() {
                    Some(Child::Node(refined)) => Ok(self.tree.name(*refined).to_s().to_string()),
                    _ => Err(ContextError::Unexpected("undefined method 'name' for nil".to_string())),
                }
            }
            _ => {
                let outer = match data.parent {
                    Some(parent) => self.full_name(parent)?,
                    None => String::new(),
                };
                Ok(self.tree.full_name(data.exp, &outer)?)
            }
        }
    }

    /// `matches?(candidates)`: whether the full name matches any candidate,
    /// strings literally and anything else as a pattern.
    pub fn matches(&self, context: ContextId, candidates: &Value) -> Result<bool, ContextError> {
        let Value::Array(candidates) = candidates else {
            return Err(ContextError::Unexpected(format!("undefined method 'any?' for an instance of {}", candidates.class_name())));
        };
        let full_name = self.full_name(context)?;
        for candidate in candidates {
            let pattern = match candidate {
                Value::Str(text) => RubyRegexp::quoted(text),
                Value::Regexp(regexp) => regexp.clone(),
                other => RubyRegexp::new(&other.to_s(), "").map_err(ContextError::Unexpected)?,
            };
            if pattern.is_match(full_name.as_bytes()) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `config_for(detector_class)`: the parent's configuration for the
    /// detector merged with this context's comment directive for it.
    pub fn config_for(&self, context: ContextId, smell_type: &str) -> Result<DetectorOptions, ContextError> {
        let mut config = match self.context(context).parent {
            Some(parent) => self.config_for(parent, smell_type)?,
            None => DetectorOptions::new(),
        };
        self.load_comment_config(context)?;
        let comment_config = self.context(context).comment_config.borrow();
        if let Some(options) = comment_config.as_ref().and_then(|config| config.get(smell_type)) {
            for (key, value) in options {
                config.insert(key.clone(), value.clone());
            }
        }
        Ok(config)
    }

    /// Reads `configuration_via_code_commment` the first time it is needed.
    fn load_comment_config(&self, context: ContextId) -> Result<(), ContextError> {
        let data = self.context(context);
        if data.comment_config.borrow().is_some() {
            return Ok(());
        }
        let comment = self.full_comment(context);
        let config = if comment.is_empty() {
            IndexMap::new()
        } else {
            let line = self.tree.line(data.exp).expect("a commented node has a location");
            code_comment::config(&comment, &CommentLocation { source: self.origin, line })?
        };
        *data.comment_config.borrow_mut() = Some(config);
        Ok(())
    }

    /// `full_comment`: the node's comments; a method without its own uses
    /// those of the node containing it, and an attribute those of its
    /// `attr_writer` call.
    fn full_comment(&self, context: ContextId) -> String {
        let data = self.context(context);
        match data.kind {
            ContextKind::Method | ContextKind::SingletonMethod => {
                let own = self.tree.full_comment(data.exp);
                match data.parent_exp {
                    Some(parent_exp) if own.is_empty() => self.tree.full_comment(parent_exp),
                    _ => own,
                }
            }
            ContextKind::Attribute | ContextKind::SingletonAttribute => {
                self.tree.full_comment(data.send_expression.expect("an attribute has a send expression"))
            }
            _ => self.tree.full_comment(data.exp),
        }
    }

    /// `local_nodes(type, ignored)`: the nodes of the types under the
    /// context's node, not descending into the ignored types, classes or
    /// modules.
    pub fn local_nodes(&self, context: ContextId, types: &[&str], ignored: &[&str]) -> Vec<NodeId> {
        let ignored = crate::node::union(ignored, &["class", "module"]);
        self.tree.each_node(self.context(context).exp, types, &ignored)
    }

    /// `singleton_method?`.
    pub fn is_singleton_method(&self, context: ContextId) -> bool {
        self.context(context).kind == ContextKind::SingletonMethod
    }

    /// `instance_method?`.
    pub fn is_instance_method_context(&self, context: ContextId) -> bool {
        self.is_instance_method(self.context(context).kind)
    }

    // ------------------------------------------------------------------
    // MethodContext

    /// `references_self?`.
    pub fn references_self(&self, context: ContextId) -> bool {
        self.tree.depends_on_instance(self.context(context).exp)
    }

    /// `uses_param?(param)`: a local variable read or assigned has the
    /// parameter's name.
    pub fn uses_param(&self, context: ContextId, param: NodeId) -> bool {
        let name = self.tree.name(param);
        self.local_nodes(context, &["lvar", "lvasgn"], &[]).into_iter().any(|node| self.tree.name(node) == name)
    }

    /// `unused_params`: the arguments (not `&block`) that are not anonymous
    /// splats, not marked unused with `_`, and not used.
    pub fn unused_params(&self, context: ContextId) -> Result<Vec<NodeId>, ContextError> {
        let arguments = self.tree.arguments(self.context(context).exp)?;
        Ok(arguments
            .into_iter()
            .filter(|param| {
                !(self.tree.is_anonymous_splat(*param) || self.tree.is_marked_unused(*param) || self.uses_param(context, *param))
            })
            .collect())
    }

    /// `uses_super_with_implicit_arguments?`: the body calls `super`
    /// without arguments.
    pub fn uses_super_with_implicit_arguments(&self, context: ContextId) -> bool {
        let body = self.tree.method_body(self.context(context).exp);
        body.is_some_and(|body| !self.tree.each_node(body, &["zsuper"], &[]).is_empty())
    }

    /// `default_assignments`: each optional parameter's name and default.
    pub fn default_assignments(&self, context: ContextId) -> Result<Vec<(Name, NodeId)>, ContextError> {
        let parameters = self.tree.parameters(self.context(context).exp)?;
        Ok(parameters
            .into_iter()
            .filter(|parameter| self.tree.is_optional_argument(*parameter))
            .map(|parameter| {
                let value = self.tree.child_node(parameter, 1).expect("an optional argument has a default");
                (self.tree.name(parameter), value)
            })
            .collect())
    }

    /// `module_function?`: never for singleton methods.
    pub fn is_module_function(&self, context: ContextId) -> bool {
        let data = self.context(context);
        data.kind == ContextKind::Method && data.visibility == Visibility::ModuleFunction
    }

    /// `non_public_visibility?`.
    pub fn has_non_public_visibility(&self, context: ContextId) -> bool {
        self.context(context).visibility != Visibility::Public
    }

    // ------------------------------------------------------------------
    // ModuleContext

    /// `node_instance_methods`: the `def` nodes in the module, outside
    /// nested modules and classes.
    pub fn node_instance_methods(&self, context: ContextId) -> Vec<NodeId> {
        self.local_nodes(context, &["def"], &[])
    }

    /// `defined_instance_methods(visibility:)`: the instance method and
    /// attribute children, of any visibility when `None`.
    pub fn defined_instance_methods(&self, context: ContextId, visibility: Option<Visibility>) -> Vec<ContextId> {
        let children = self.children_where(context, |kind| self.is_instance_method(kind));
        match visibility {
            None => children,
            Some(visibility) => {
                children.into_iter().filter(|child| self.context(*child).visibility == visibility).collect()
            }
        }
    }

    /// `instance_method_calls`: the calls made in instance methods.
    pub fn instance_method_calls(&self, context: ContextId) -> Vec<ContextId> {
        self.defined_instance_methods(context, None)
            .into_iter()
            .flat_map(|method| self.children_where(method, |kind| kind == ContextKind::Send))
            .collect()
    }

    /// `instance_method_names_via_to_call`: the symbols in calls to
    /// `method` (`method(:name)`).
    pub fn instance_method_names_via_to_call(&self, context: ContextId) -> Vec<Name> {
        self.instance_method_calls(context)
            .into_iter()
            .filter(|call| self.name(*call).is_symbol("method"))
            .flat_map(|call| self.local_nodes(call, &["sym"], &[]))
            .map(|sym| self.tree.name(sym))
            .collect()
    }

    /// `descriptively_commented?`: the comment before the module has at
    /// least two words. Reek reads its directives again, without a line,
    /// so a bad directive fails formatting its error message.
    pub fn is_descriptively_commented(&self, context: ContextId) -> Result<bool, ContextError> {
        let comment = self.tree.leading_comment(self.context(context).exp);
        if code_comment::config(&comment, &CommentLocation { source: "", line: 0 }).is_err() {
            return Err(ContextError::Unexpected("can't convert nil into Integer".to_string()));
        }
        Ok(code_comment::is_descriptive(&comment))
    }

    /// `namespace_module?`: a module or class whose body only defines
    /// constants, classes and modules; never a constant assignment.
    pub fn is_namespace_module(&self, context: ContextId) -> bool {
        let exp = self.context(context).exp;
        if self.tree.ty(exp) == "casgn" {
            return false;
        }
        let children = self.tree.direct_children(exp);
        !children.is_empty() && children.iter().all(|child| matches!(self.tree.ty(*child), "casgn" | "class" | "module"))
    }
}

/// `names.include?(child.name)`: a name equals a Symbol or String child
/// with the same text.
fn name_equals(name: &Name, candidate: &Child) -> bool {
    match (name, candidate) {
        (Name::Symbol(name), Child::Sym(bytes)) | (Name::String(name), Child::Str(bytes)) => name.as_bytes() == &**bytes,
        (Name::Nil, Child::Nil) => true,
        _ => false,
    }
}

/// `ContextBuilder`.
struct ContextBuilder<'tree> {
    contexts: ContextTree<'tree>,
    current_context: ContextId,
}

impl ContextBuilder<'_> {
    /// `build(exp, parent_exp)`: the node's `process_<type>`, or `process`.
    fn build(&mut self, exp: NodeId, parent_exp: Option<NodeId>) -> Result<(), ContextError> {
        match self.contexts.tree.ty(exp) {
            "module" | "class" => self.process_module(exp),
            "sclass" => self.process_sclass(exp),
            "casgn" => self.process_casgn(exp),
            "def" => self.process_def(exp, parent_exp),
            "defs" => self.process_defs(exp, parent_exp),
            "send" => self.process_send(exp),
            "op_asgn" => self.process_op_asgn(exp),
            "ivar" | "ivasgn" | "super" => self.process_ivar(exp),
            "self" | "zsuper" => {
                self.contexts.record_use_of_self(self.current_context);
                Ok(())
            }
            "block" => self.process_block(exp),
            "begin" | "kwbegin" => self.process_begin(exp),
            "if" => self.process_if(exp),
            "while" | "until" => self.process_while(exp),
            "for" => self.process_for(exp),
            "rescue" => self.process_rescue(exp),
            "resbody" => self.process_resbody(exp),
            "case" => self.process_case(exp),
            "when" => self.process_when(exp),
            _ => self.process(exp),
        }
    }

    /// `process(exp)`: builds each node child.
    fn process(&mut self, exp: NodeId) -> Result<(), ContextError> {
        let tree = self.contexts.tree;
        for child in tree.child_nodes(exp) {
            self.build(child, Some(exp))?;
        }
        Ok(())
    }

    fn process_module(&mut self, exp: NodeId) -> Result<(), ContextError> {
        self.inside_new_context(ContextKind::Module, exp, None, |builder| builder.process(exp))
    }

    fn process_sclass(&mut self, exp: NodeId) -> Result<(), ContextError> {
        self.inside_new_context(ContextKind::Ghost, exp, None, |builder| builder.process(exp))
    }

    fn process_casgn(&mut self, exp: NodeId) -> Result<(), ContextError> {
        if self.contexts.tree.defines_module(exp) {
            self.process_module(exp)
        } else {
            self.process(exp)
        }
    }

    /// A `def` is a singleton method in `class << self`, otherwise a method.
    fn process_def(&mut self, exp: NodeId, parent_exp: Option<NodeId>) -> Result<(), ContextError> {
        let kind = match self.contexts.context(self.current_context).kind {
            ContextKind::Ghost | ContextKind::SingletonMethod => ContextKind::SingletonMethod,
            _ => ContextKind::Method,
        };
        self.process_method(kind, exp, parent_exp)
    }

    fn process_defs(&mut self, exp: NodeId, parent_exp: Option<NodeId>) -> Result<(), ContextError> {
        self.process_method(ContextKind::SingletonMethod, exp, parent_exp)
    }

    fn process_method(&mut self, kind: ContextKind, exp: NodeId, parent_exp: Option<NodeId>) -> Result<(), ContextError> {
        self.inside_new_context(kind, exp, parent_exp, |builder| {
            let body = builder.contexts.tree.method_body(exp);
            builder.increase_statement_count_by(usize::from(body.is_some()));
            builder.process(exp)
        })
    }

    fn process_send(&mut self, exp: NodeId) -> Result<(), ContextError> {
        self.process(exp)?;
        let kind = self.contexts.context(self.current_context).kind;
        if kind.is_module_context() {
            self.handle_send_for_modules(exp)
        } else if kind.is_method_context() {
            self.handle_send_for_methods(exp)
        } else {
            Ok(())
        }
    }

    fn process_op_asgn(&mut self, exp: NodeId) -> Result<(), ContextError> {
        self.contexts.record_call_to(self.current_context, exp);
        self.process(exp)
    }

    /// `process_ivar`, `process_ivasgn` and `process_super`.
    fn process_ivar(&mut self, exp: NodeId) -> Result<(), ContextError> {
        self.contexts.record_use_of_self(self.current_context);
        self.process(exp)
    }

    fn process_block(&mut self, exp: NodeId) -> Result<(), ContextError> {
        let tree = self.contexts.tree;
        self.increase_statement_count_by(usize::from(tree.child_node(exp, 2).is_some()));
        let call = tree.child_node(exp, 0).expect("a block has a call");
        if tree.name(call).is_symbol("refine") {
            self.inside_new_context(ContextKind::Refinement, exp, None, |builder| builder.process(exp))
        } else {
            self.process(exp)
        }
    }

    /// `process_begin` and `process_kwbegin`: each statement counts, the
    /// `begin` itself does not.
    fn process_begin(&mut self, exp: NodeId) -> Result<(), ContextError> {
        self.increase_statement_count_by(self.contexts.tree.children(exp).len());
        self.decrease_statement_count();
        self.process(exp)
    }

    fn process_if(&mut self, exp: NodeId) -> Result<(), ContextError> {
        let tree = self.contexts.tree;
        self.increase_statement_count_by(usize::from(tree.child_node(exp, 1).is_some()));
        self.increase_statement_count_by(usize::from(tree.child_node(exp, 2).is_some()));
        self.decrease_statement_count();
        self.process(exp)
    }

    /// `process_while` and `process_until`.
    fn process_while(&mut self, exp: NodeId) -> Result<(), ContextError> {
        self.increase_statement_count_by(usize::from(self.contexts.tree.child_node(exp, 1).is_some()));
        self.decrease_statement_count();
        self.process(exp)
    }

    fn process_for(&mut self, exp: NodeId) -> Result<(), ContextError> {
        self.increase_statement_count_by(usize::from(self.contexts.tree.child_node(exp, 2).is_some()));
        self.decrease_statement_count();
        self.process(exp)
    }

    fn process_rescue(&mut self, exp: NodeId) -> Result<(), ContextError> {
        self.increase_statement_count_by(usize::from(self.contexts.tree.child_node(exp, 0).is_some()));
        self.decrease_statement_count();
        self.process(exp)
    }

    /// The exception variable and the body each count.
    fn process_resbody(&mut self, exp: NodeId) -> Result<(), ContextError> {
        let present = self.contexts.tree.children(exp).iter().skip(1).filter(|child| !child.is_nil()).count();
        self.increase_statement_count_by(present);
        self.process(exp)
    }

    fn process_case(&mut self, exp: NodeId) -> Result<(), ContextError> {
        let else_body = self.contexts.tree.children(exp).last().and_then(Child::node);
        self.increase_statement_count_by(usize::from(else_body.is_some()));
        self.decrease_statement_count();
        self.process(exp)
    }

    fn process_when(&mut self, exp: NodeId) -> Result<(), ContextError> {
        let body = self.contexts.tree.children(exp).last().and_then(Child::node);
        self.increase_statement_count_by(usize::from(body.is_some()));
        self.process(exp)
    }

    fn increase_statement_count_by(&mut self, count: usize) {
        let owner = self.contexts.statement_counter_owner(self.current_context);
        self.contexts.contexts[owner.0].statement_count += count as i64;
    }

    fn decrease_statement_count(&mut self) {
        let owner = self.contexts.statement_counter_owner(self.current_context);
        self.contexts.contexts[owner.0].statement_count -= 1;
    }

    fn inside_new_context(
        &mut self,
        kind: ContextKind,
        exp: NodeId,
        parent_exp: Option<NodeId>,
        body: impl FnOnce(&mut Self) -> Result<(), ContextError>,
    ) -> Result<(), ContextError> {
        let new_context = self.append_new_context(kind, exp)?;
        self.contexts.contexts[new_context.0].parent_exp = parent_exp;
        let original = std::mem::replace(&mut self.current_context, new_context);
        body(self)?;
        self.current_context = original;
        Ok(())
    }

    fn append_new_context(&mut self, kind: ContextKind, exp: NodeId) -> Result<ContextId, ContextError> {
        let new_context = self.contexts.new_context(kind, exp);
        self.contexts.register_with_parent(new_context, self.current_context)?;
        Ok(new_context)
    }

    fn handle_send_for_modules(&mut self, exp: NodeId) -> Result<(), ContextError> {
        let tree = self.contexts.tree;
        let arg_names: Vec<Child> = tree
            .send_args(exp)
            .iter()
            .map(|arg| match arg.node().and_then(|arg| tree.children(arg).first()) {
                Some(first) => first.clone(),
                None => Child::Nil,
            })
            .collect();
        self.contexts.track_visibility(self.current_context, &tree.name(exp), &arg_names)?;
        self.register_attributes(exp)
    }

    fn handle_send_for_methods(&mut self, exp: NodeId) -> Result<(), ContextError> {
        self.append_new_context(ContextKind::Send, exp)?;
        self.contexts.record_call_to(self.current_context, exp);
        Ok(())
    }

    /// One attribute context per argument of an attribute writer.
    fn register_attributes(&mut self, exp: NodeId) -> Result<(), ContextError> {
        let tree = self.contexts.tree;
        if !tree.is_attribute_writer(exp) {
            return Ok(());
        }
        let kind = match self.contexts.context(self.current_context).kind {
            ContextKind::Ghost => ContextKind::SingletonAttribute,
            _ => ContextKind::Attribute,
        };
        for arg in tree.send_args(exp).iter().filter_map(Child::node) {
            let attribute = self.append_new_context(kind, arg)?;
            self.contexts.contexts[attribute.0].send_expression = Some(exp);
        }
        Ok(())
    }
}
