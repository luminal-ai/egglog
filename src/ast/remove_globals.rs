//! Remove global variables from the program by translating
//! them into functions with no arguments.
//! This requires type information, so it is done after type checking.
//! Primitives are translated into functions with a primitive output.
//! When a globally-bound primitive value is used in the actions of a rule,
//! we add a new variable to the query bound to the primitive value.
//!
//! LUMINAL PATCH: a global of an eq-sort is not a table of its own. Every
//! such global of one sort is a row of that sort's let table
//! (`@let-table:<sort>`, `(i64) -> <sort>`), keyed by the global's ordinal
//! in declaration order ([`LetTables`]). A program binding every value of a
//! captured model (the 40-layer DeepSeek graph: 432k `let`s) otherwise
//! carried one database table per binding, which every rebuild visits.
//! The bound class, its canonicalization and every reference are the same;
//! the snapshot exporters still report each global's name on its class.

use crate::*;
use crate::{core::ResolvedCall, typechecking::FuncType};
use egglog_ast::generic_ast::{GenericAction, GenericExpr, GenericFact, GenericRule};

/// Name prefix of the per-sort let tables.
pub const LET_TABLE_PREFIX: &str = "@let-table:";

/// The let tables of an e-graph and the eq-sort globals stored in them.
#[derive(Clone, Default)]
pub struct LetTables {
    /// Sort name -> its let table's signature.
    tables: HashMap<String, Arc<FuncType>>,
    /// Global name -> its key (ordinal in declaration order).
    keys: HashMap<String, i64>,
    /// Key -> global name.
    names: Vec<String>,
    /// Globals declared since the last drain, for shadowing checks.
    pending: Vec<(String, Span)>,
    /// Keep every global in its own zero-argument function, as upstream does.
    /// Set by [`crate::file_supports_proofs`], whose check reads the resolved
    /// program as upstream's global removal writes it.
    pub(crate) disabled: bool,
}

impl LetTables {
    /// The global named by `key` in its sort's let table.
    pub fn name(&self, key: i64) -> Option<&str> {
        usize::try_from(key).ok().and_then(|key| self.names.get(key)).map(String::as_str)
    }

    /// The number of globals stored in let tables.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Whether `function` is a let table that this e-graph declared for its
    /// globals. A function of the same name declared by program text (a
    /// resolved program run again in another e-graph) is an ordinary function.
    pub fn declares(&self, function: &str) -> bool {
        function
            .strip_prefix(LET_TABLE_PREFIX)
            .and_then(|sort| self.tables.get(sort))
            .is_some_and(|table| table.name == function)
    }

    pub(crate) fn drain_pending(&mut self) -> Vec<(String, Span)> {
        std::mem::take(&mut self.pending)
    }

    /// The call reading `var` from its let table, if it is stored in one.
    fn lookup(&self, span: &Span, var: &ResolvedVar) -> Option<ResolvedExpr> {
        let key = *self.keys.get(&var.name)?;
        let table = self.tables.get(var.sort.name())?;
        Some(GenericExpr::Call(
            span.clone(),
            ResolvedCall::Func(table.clone()),
            vec![GenericExpr::Lit(span.clone(), Literal::Int(key))],
        ))
    }
}

struct GlobalRemover<'a> {
    fresh: &'a mut SymbolGen,
    lets: &'a mut LetTables,
    type_info: &'a TypeInfo,
}

/// Removes all globals from a program.
/// No top level lets are allowed after this pass,
/// nor any variable that references a global.
/// Adds new functions for global variables
/// and replaces references to globals with
/// references to the new functions.
/// e.g.
/// ```ignore
/// (let x 3)
/// (Add x x)
/// ```
/// becomes
/// ```ignore
/// (function x () i64)
/// (set (x) 3)
/// (Add (x) (x))
/// ```
/// (an eq-sort global is instead a row of its sort's let table: see the
/// module documentation).
///
/// If later, this global is referenced in a rule:
/// ```ignore
/// (rule ((Neg y))
///       ((Add x x)))
/// ```
/// We instrument the query to make the value available:
/// ```ignore
/// (rule ((Neg y)
///        (= fresh_var_for_x (x)))
///       ((Add fresh_var_for_x fresh_var_for_x)))
/// ```
pub(crate) fn remove_globals(
    prog: Vec<ResolvedNCommand>,
    fresh: &mut SymbolGen,
    lets: &mut LetTables,
    type_info: &TypeInfo,
) -> Vec<ResolvedNCommand> {
    let mut remover = GlobalRemover { fresh, lets, type_info };
    prog.into_iter()
        .flat_map(|cmd| remover.remove_globals_cmd(cmd))
        .collect()
}

fn resolved_var_to_call(var: &ResolvedVar) -> ResolvedCall {
    assert!(
        var.is_global_ref,
        "resolved_var_to_call called on non-global var"
    );
    ResolvedCall::Func(Arc::new(FuncType {
        name: var.name.clone(),
        subtype: FunctionSubtype::Custom,
        input: vec![],
        output: var.sort.clone(),
    }))
}

/// The expression reading global `var`: its let-table row, or its own
/// zero-argument function.
fn global_read(lets: &LetTables, span: &Span, var: &ResolvedVar) -> ResolvedExpr {
    lets.lookup(span, var)
        .unwrap_or_else(|| GenericExpr::Call(span.clone(), resolved_var_to_call(var), vec![]))
}

/// TODO (yz) it would be better to implement replace_global_var
/// as a function from ResolvedVar to ResolvedExpr
/// and use it as an argument to `subst` instead of `visit_expr`,
/// but we have not implemented `subst` for command.
fn replace_global_vars(lets: &LetTables, expr: ResolvedExpr) -> ResolvedExpr {
    match expr.get_global_var() {
        Some(resolved_var) => global_read(lets, &expr.span(), &resolved_var),
        None => expr,
    }
}

pub(crate) fn remove_globals_expr(lets: &LetTables, expr: ResolvedExpr) -> ResolvedExpr {
    expr.visit_exprs(&mut |expr| replace_global_vars(lets, expr))
}

fn remove_globals_action(lets: &LetTables, action: ResolvedAction) -> ResolvedAction {
    action.visit_exprs(&mut |expr| replace_global_vars(lets, expr))
}

impl GlobalRemover<'_> {
    /// The let table of `sort`, declared (returned as a command) on first use.
    fn let_table(&mut self, span: &Span, sort: &ArcSort) -> (Arc<FuncType>, Option<ResolvedNCommand>) {
        if let Some(table) = self.lets.tables.get(sort.name()) {
            return (table.clone(), None);
        }
        let name = format!("{LET_TABLE_PREFIX}{}", sort.name());
        let key_sort = self
            .type_info
            .get_sort_by_name("i64")
            .expect("i64 is a base sort")
            .clone();
        let table = Arc::new(FuncType {
            name: name.clone(),
            subtype: FunctionSubtype::Custom,
            input: vec![key_sort],
            output: sort.clone(),
        });
        self.lets.tables.insert(sort.name().to_owned(), table.clone());
        let decl = ResolvedFunctionDecl {
            name,
            subtype: FunctionSubtype::Custom,
            schema: Schema {
                input: vec!["i64".to_owned()],
                output: sort.name().to_owned(),
            },
            merge: None,
            cost: None,
            unextractable: true,
            internal_hidden: true,
            internal_let: false,
            span: span.clone(),
            term_constructor: None,
        };
        (table, Some(GenericNCommand::Function(decl)))
    }

    fn remove_globals_cmd(&mut self, cmd: ResolvedNCommand) -> Vec<ResolvedNCommand> {
        match cmd {
            GenericNCommand::CoreAction(action) => match action {
                GenericAction::Let(span, name, expr)
                    if expr.output_type().is_eq_sort() && !self.lets.disabled =>
                {
                    let ty = expr.output_type();
                    let (table, declaration) = self.let_table(&span, &ty);
                    let key = i64::try_from(self.lets.names.len()).expect("let keys fit in i64");
                    let value = remove_globals_expr(self.lets, expr);
                    self.lets.keys.insert(name.name.clone(), key);
                    self.lets.names.push(name.name.clone());
                    self.lets.pending.push((name.name, span.clone()));
                    declaration
                        .into_iter()
                        .chain(std::iter::once(GenericNCommand::CoreAction(GenericAction::Set(
                            span.clone(),
                            ResolvedCall::Func(table),
                            vec![GenericExpr::Lit(span, Literal::Int(key))],
                            value,
                        ))))
                        .collect()
                }
                GenericAction::Let(span, name, expr) => {
                    let ty = expr.output_type();

                    let resolved_call = ResolvedCall::Func(Arc::new(FuncType {
                        name: name.name.clone(),
                        subtype: FunctionSubtype::Custom,
                        input: vec![],
                        output: ty.clone(),
                    }));
                    let func_decl = ResolvedFunctionDecl {
                        name: name.name,
                        subtype: FunctionSubtype::Custom,
                        schema: Schema {
                            input: vec![],
                            output: ty.name().to_owned(),
                        },
                        merge: None,
                        cost: None,
                        unextractable: true,
                        internal_hidden: false,
                        internal_let: true,
                        span: span.clone(),
                        term_constructor: None,
                    };
                    vec![
                        GenericNCommand::Function(func_decl),
                        GenericNCommand::CoreAction(GenericAction::Set(
                            span,
                            resolved_call,
                            vec![],
                            remove_globals_expr(self.lets, expr),
                        )),
                    ]
                }
                _ => vec![GenericNCommand::CoreAction(remove_globals_action(self.lets, action))],
            },
            GenericNCommand::NormRule { rule } => {
                // A map from the global variables in actions to their new names
                // in the query.
                let mut globals = HashMap::default();
                rule.head.clone().visit_exprs(&mut |expr| {
                    if let Some(resolved_var) = expr.get_global_var() {
                        let new_name = self.fresh.fresh(&resolved_var.name);
                        globals.insert(
                            resolved_var.clone(),
                            GenericExpr::Var(
                                expr.span(),
                                ResolvedVar {
                                    name: new_name,
                                    sort: resolved_var.sort.clone(),
                                    is_global_ref: false,
                                },
                            ),
                        );
                    }
                    expr
                });
                let lets = &*self.lets;
                let new_facts: Vec<ResolvedFact> = globals
                    .iter()
                    .map(|(old, new)| {
                        GenericFact::Eq(new.span(), global_read(lets, &new.span(), old), new.clone())
                    })
                    .collect();

                let new_rule = GenericRule {
                    span: rule.span,
                    // instrument the old facts and add the new facts to the end
                    body: rule
                        .body
                        .iter()
                        .map(|fact| fact.clone().visit_exprs(&mut |expr| replace_global_vars(lets, expr)))
                        .chain(new_facts)
                        .collect(),
                    // replace references to globals with the newly bound names
                    head: rule.head.clone().visit_exprs(&mut |expr| {
                        if let Some(resolved_var) = expr.get_global_var() {
                            globals.get(&resolved_var).unwrap().clone()
                        } else {
                            expr
                        }
                    }),
                    name: rule.name.clone(),
                    ruleset: rule.ruleset.clone(),
                    eval_mode: rule.eval_mode,
                    no_decomp: rule.no_decomp,
                    include_subsumed: rule.include_subsumed,
                };
                vec![GenericNCommand::NormRule { rule: new_rule }]
            }
            // Handle the corner case where a global command is wrap in (fail )
            GenericNCommand::Fail(span, cmd) => {
                let mut removed = self.remove_globals_cmd(*cmd);
                let last = removed.pop().unwrap();
                let boxed_last = Box::new(last);
                let new_command = GenericNCommand::Fail(span, boxed_last);
                removed.push(new_command);
                removed
            }
            _ => {
                let lets = &*self.lets;
                vec![cmd.visit_exprs(&mut |expr| replace_global_vars(lets, expr))]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::*;

    const PROGRAM: &str = r#"
        (datatype Math (Num i64) (Add Math Math))
        (let a (Num 1))
        (let b (Add a a))
        (let n 3)
        (let c (Num n))
        (union a c)
        (rule ((= x (Add y y))) ((Add b x)) :name "uses-a-global")
        (run 1)
        (check (= (Add a a) b))
        (check (= c (Num 1)))
        (check (Add b b))
    "#;

    #[test]
    fn eq_sort_globals_share_one_table_per_sort() {
        let mut egraph = EGraph::default();
        egraph.parse_and_run_program(None, PROGRAM).unwrap();
        let tables: Vec<_> = egraph
            .functions_iter()
            .filter(|(_, f)| f.is_let_table())
            .map(|(name, f)| (name.clone(), egraph.snapshot_reader().table_size(f)))
            .collect();
        assert_eq!(tables, [(format!("{}Math", super::LET_TABLE_PREFIX), 3)]);
        // The primitive global keeps its own zero-argument function.
        assert!(egraph.functions_iter().any(|(name, f)| name == "n" && f.is_let_binding()));
        let rows: Vec<_> = egraph.let_table_rows().iter().map(|(name, ..)| *name).collect();
        assert_eq!(rows, ["a", "b", "c"]);
        // Each global still names its class, in declaration order.
        let serialized = egraph.serialize(SerializeConfig::default()).egraph;
        let mut lets: Vec<_> = serialized
            .class_data
            .values()
            .filter_map(|data| data.extra.get("let").cloned())
            .collect();
        lets.sort();
        assert_eq!(lets, ["a, c", "b", "n"]);
        let mut snapshot = serialized;
        assert!(egraph.refresh_serialized_subsumption(&mut snapshot, &[]));
    }

    #[test]
    fn eq_sort_globals_are_still_checked_for_shadowing() {
        let mut egraph = EGraph::default();
        let error = egraph
            .parse_and_run_program(None, "(datatype M (K i64)) (let a (K 1)) (let a (K 2))")
            .unwrap_err();
        assert!(matches!(error, Error::Shadowing(..)), "{error}");
    }
}
