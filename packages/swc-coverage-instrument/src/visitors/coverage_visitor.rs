use swc_core::{
    common::{comments::Comments, util::take::Take, Mark, SourceMapper, SyntaxContext, DUMMY_SP},
    ecma::{
        ast::*,
        utils::{IdentUsageFinder, IsDirective},
        visit::{noop_visit_mut_type, VisitMut, VisitMutWith, VisitWith},
    },
};
use tracing::instrument;

use crate::{
    create_instrumentation_visitor, instrumentation_counter_helper,
    instrumentation_stmt_counter_helper, instrumentation_visitor, InstrumentOptions,
};

create_instrumentation_visitor!(CoverageVisitor {
    file_path: String,
    json_context: SyntaxContext
});

/// Public interface to create a visitor performs transform to inject
/// coverage instrumentation counter.
pub fn create_coverage_instrumentation_visitor<C: Clone + Comments, S: SourceMapper>(
    source_map: std::sync::Arc<S>,
    comments: C,
    instrument_options: InstrumentOptions,
    filename: String,
) -> CoverageVisitor<C, S> {
    // create a function name ident for the injected coverage instrumentation counters.
    crate::create_coverage_fn_ident(&filename);

    let mut cov = crate::SourceCoverage::new(filename.to_string(), instrument_options.report_logic);
    cov.set_input_source_map(&instrument_options.input_source_map);

    CoverageVisitor::new(
        source_map,
        comments.clone(),
        std::rc::Rc::new(std::cell::RefCell::new(cov)),
        instrument_options,
        vec![],
        None,
        filename,
        SyntaxContext::empty(),
    )
}

impl<C: Clone + Comments, S: SourceMapper> CoverageVisitor<C, S> {
    /// Reuse a global JSON reference already present in the program. Introducing
    /// one into a file that shadows JSON can rename user bindings in function source.
    pub fn with_compact_json_context(mut self, program: &Program, unresolved_mark: Mark) -> Self {
        if self.instrument_options.compact {
            let ctxt = SyntaxContext::empty().apply_mark(unresolved_mark);
            let json = Ident::new("JSON".into(), DUMMY_SP, ctxt);
            if IdentUsageFinder::find(&json, program) {
                self.json_context = ctxt;
            }
        }
        self
    }

    instrumentation_counter_helper!();
    instrumentation_stmt_counter_helper!();

    /// Not implemented.
    /// TODO: is this required?
    fn is_instrumented_already(&self) -> bool {
        return false;
    }

    /// Create coverage instrumentation template exprs to be injected into the top of the transformed output.
    fn get_coverage_templates(&mut self) -> (Stmt, Stmt) {
        self.cov.borrow_mut().freeze();

        //TODO: option: global coverage variable scope. (optional, default `this`)
        let coverage_global_scope = "this";
        //TODO: option: use an evaluated function to find coverageGlobalScope.
        let coverage_global_scope_func = true;

        let gv_template = if coverage_global_scope_func {
            // TODO: path.scope.getBinding('Function')
            let is_function_binding_scope = false;

            if is_function_binding_scope {
                /*
                gvTemplate = globalTemplateAlteredFunction({
                    GLOBAL_COVERAGE_SCOPE: T.stringLiteral(
                        'return ' + opts.coverageGlobalScope
                    )
                });
                 */
                unimplemented!("");
            } else {
                crate::create_global_stmt_template(coverage_global_scope)
            }
        } else {
            unimplemented!("");
            /*
            gvTemplate = globalTemplateVariable({
                GLOBAL_COVERAGE_SCOPE: opts.coverageGlobalScope
            });
            */
        };

        let coverage_template = crate::create_coverage_fn_decl(
            &self.instrument_options.coverage_variable,
            gv_template,
            &self.cov_fn_ident,
            &self.file_path,
            self.cov.borrow().as_ref(),
            &self.comments,
            self.instrument_options.debug_initial_coverage_comment,
            self.instrument_options.compact.then_some(self.json_context),
        );

        // explicitly call this.varName to ensure coverage is always initialized
        let call_coverage_template_stmt = Stmt::Expr(ExprStmt {
            span: DUMMY_SP,
            expr: Box::new(Expr::Call(CallExpr {
                callee: Callee::Expr(Box::new(Expr::Ident(self.cov_fn_ident.clone()))),
                ..CallExpr::dummy()
            })),
        });

        (coverage_template, call_coverage_template_stmt)
    }
}

impl<C: Clone + Comments, S: SourceMapper> VisitMut for CoverageVisitor<C, S> {
    instrumentation_visitor!();

    #[instrument(skip_all, fields(node = %self.print_node()))]
    fn visit_mut_program(&mut self, program: &mut Program) {
        self.nodes.push(crate::Node::Program);
        if crate::hint_comments::should_ignore_file(&self.comments, program) {
            return;
        }

        if self.is_instrumented_already() {
            return;
        }

        program.visit_mut_children_with(self);
        self.nodes.pop();
    }

    #[instrument(skip_all, fields(node = %self.print_node()))]
    fn visit_mut_module_items(&mut self, items: &mut Vec<ModuleItem>) {
        if self.is_instrumented_already() {
            return;
        }

        let root_exists = match self.nodes.get(0) {
            Some(node) => node == &crate::Node::Program,
            _ => false,
        };

        // Articulate root by injecting Program node if visut_mut_program is not called.
        // TODO: Need to figure out why custom_js_pass doesn't hit visit_mut_program
        // instead of manually injecting node here
        if !root_exists {
            let mut new_nodes = vec![crate::Node::Program];
            new_nodes.extend(self.nodes.drain(..));
            self.nodes = new_nodes;
        }

        // TODO: Should module_items need to be added in self.nodes?
        let mut new_items = vec![];
        for mut item in items.drain(..) {
            if let ModuleItem::Stmt(stmt) = &item {
                // Do not create coverage instrumentation for directives.
                if stmt.directive_continue() {
                    new_items.push(item);
                    continue;
                }
            }

            let (old, _ignore_current) = match &mut item {
                ModuleItem::ModuleDecl(decl) => self.on_enter(decl),
                ModuleItem::Stmt(stmt) => self.on_enter(stmt),
                #[cfg(swc_ast_unknown)]
                _ => continue,
            };

            // https://github.com/kwonoj/swc-plugin-coverage-instrument/issues/277
            // Add statement counter for export const declarations to match istanbul behavior
            // Istanbul treats export const and export var differently:
            // - export const: adds statement counter for the export declaration
            // - export var: only instruments the initializer, no separate export counter
            if let ModuleItem::ModuleDecl(ModuleDecl::ExportDecl(export_decl)) = &item {
                if let Decl::Var(var_decl) = &export_decl.decl {
                    if var_decl.kind == VarDeclKind::Const {
                        self.mark_prepend_stmt_counter(&export_decl.span);
                    }
                }
            }

            item.visit_mut_children_with(self);

            new_items.extend(self.before.drain(..).map(|v| ModuleItem::Stmt(v)));
            new_items.push(item);
            self.on_exit(old);
        }
        *items = new_items;

        let (coverage_template, call_coverage_template_stmt) = self.get_coverage_templates();

        // prepend template to the top of the code
        if items.len() >= 1 {
            items.insert(1, ModuleItem::Stmt(coverage_template));
            items.insert(2, ModuleItem::Stmt(call_coverage_template_stmt));
        } else {
            items.push(ModuleItem::Stmt(coverage_template));
            items.push(ModuleItem::Stmt(call_coverage_template_stmt));
        }

        if !root_exists {
            self.nodes.pop();
        }
    }

    #[instrument(skip_all, fields(node = %self.print_node()))]
    fn visit_mut_script(&mut self, items: &mut Script) {
        if self.is_instrumented_already() {
            return;
        }

        let mut new_items = vec![];
        for mut item in items.body.drain(..) {
            item.visit_mut_children_with(self);
            new_items.extend(self.before.drain(..));
            new_items.push(item);
        }
        items.body = new_items;

        let (coverage_template, call_coverage_template_stmt) = self.get_coverage_templates();

        // prepend template to the top of the code
        items.body.insert(0, coverage_template);
        items.body.insert(1, call_coverage_template_stmt);
    }

    // ExportDefaultDeclaration: entries(), // ignore processing only
    #[instrument(skip_all, fields(node = %self.print_node()))]
    fn visit_mut_export_default_decl(&mut self, export_default_decl: &mut ExportDefaultDecl) {
        let (old, ignore_current) = self.on_enter(export_default_decl);
        match ignore_current {
            Some(crate::hint_comments::IgnoreScope::Next) => {}
            _ => {
                // noop
                export_default_decl.visit_mut_children_with(self);
            }
        }
        self.on_exit(old);
    }

    // ExportNamedDeclaration: entries(), // ignore processing only
    #[instrument(skip_all, fields(node = %self.print_node()))]
    fn visit_mut_export_decl(&mut self, export_named_decl: &mut ExportDecl) {
        let (old, ignore_current) = self.on_enter(export_named_decl);
        match ignore_current {
            Some(crate::hint_comments::IgnoreScope::Next) => {}
            _ => {
                // noop
                export_named_decl.visit_mut_children_with(self);
            }
        }
        self.on_exit(old);
    }

    // DebuggerStatement: entries(coverStatement),
    #[instrument(skip_all, fields(node = %self.print_node()))]
    fn visit_mut_debugger_stmt(&mut self, debugger_stmt: &mut DebuggerStmt) {
        let (old, ignore_current) = self.on_enter(debugger_stmt);
        match ignore_current {
            Some(crate::hint_comments::IgnoreScope::Next) => {}
            _ => {
                debugger_stmt.visit_mut_children_with(self);
            }
        }
        self.on_exit(old);
    }
}
