//! The buttons without a tooltip.
//!
//! A button is `Button::new()`, a view whose node is given `Role::Button`, and one that hears clicks
//! and does not say what else it is. Its tooltip is `.does(…)`
//! or `.tip(…)` in the same chain of calls, or `tooltip_label(…)` or `Tooltip::new(…)` around it.
//! A button in the `.children(…)` of another needs its own.

use proc_macro2::Span;
use syn::{
    Expr, ExprCall, ExprMacro, ExprMethodCall, ExprPath, Item, Path, Token,
    punctuated::Punctuated,
    spanned::Spanned,
    visit::{self, Visit},
};

use crate::source::Source;

pub(crate) struct Bare {
    /// The function it is in, and which of its bare buttons it is, from 1.
    pub(crate) function: String,
    pub(crate) number: usize,
    pub(crate) at: Span,
}

pub(crate) fn without_tooltip(source: &Source) -> Vec<Bare> {
    let mut finder = Finder::default();
    source
        .items
        .iter()
        .for_each(|item: &Item| finder.visit_item(item));
    finder.found
}

#[derive(Default)]
struct Finder {
    function: String,
    /// What is visited is in something with a tooltip.
    has_tooltip: bool,
    found: Vec<Bare>,
}

impl Finder {
    fn within(&mut self, has_tooltip: bool, visit: impl FnOnce(&mut Self)) {
        let before = std::mem::replace(&mut self.has_tooltip, has_tooltip);
        visit(self);
        self.has_tooltip = before;
    }

    fn found(&mut self, at: Span) {
        if self.has_tooltip {
            return;
        }
        let of_function = |bare: &&Bare| bare.function == self.function;
        let number = self.found.iter().filter(of_function).count() + 1;
        self.found.push(Bare {
            function: self.function.clone(),
            number,
            at,
        });
    }

    fn function(&mut self, name: String, visit: impl FnOnce(&mut Self)) {
        let before = std::mem::replace(&mut self.function, name);
        self.within(false, visit);
        self.function = before;
    }
}

impl<'ast> Visit<'ast> for Finder {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.function(item.sig.ident.to_string(), |finder| {
            visit::visit_item_fn(finder, item);
        });
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.function(item.sig.ident.to_string(), |finder| {
            visit::visit_impl_item_fn(finder, item);
        });
    }

    fn visit_expr_method_call(&mut self, last: &'ast ExprMethodCall) {
        let mut calls = vec![last];
        let mut root = &*last.receiver;
        while let Expr::MethodCall(call) = root {
            calls.push(call);
            root = &call.receiver;
        }
        let is_tooltip =
            |call: &&ExprMethodCall| call.method == "does" || call.method == "tip";
        let has_tooltip = self.has_tooltip || calls.iter().any(is_tooltip);
        // A row of a list can be made of a button.
        let has_role = calls
            .iter()
            .filter(|call| !call.method.to_string().starts_with("children"))
            .any(|call| call.args.iter().any(sets_role));
        let is_button = matches!(root, Expr::Call(call) if ends_with(&call.func, "Button", "new"));
        if !(has_role && is_button) {
            self.within(has_tooltip, |finder| finder.visit_expr(root));
        }
        let names_button =
            calls.iter().any(|call| call.args.iter().any(names_button));
        if calls.iter().any(|call| hears_clicks(call))
            && !(has_role || is_button || names_button)
        {
            self.within(has_tooltip, |finder| finder.found(last.method.span()));
        }
        for call in calls {
            let is_inside = call.method.to_string().starts_with("children");
            self.within(has_tooltip && !is_inside, |finder| {
                call.args.iter().for_each(|arg| finder.visit_expr(arg));
            });
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if ends_with(&call.func, "Button", "new") {
            self.found(call.span());
        }
        let is_tooltip = ends_with(&call.func, "Tooltip", "new")
            || matches!(&*call.func, Expr::Path(path)
                if path.path.segments.last().is_some_and(|it| it.ident == "tooltip_label"));
        self.within(self.has_tooltip || is_tooltip, |finder| {
            visit::visit_expr_call(finder, call);
        });
    }

    fn visit_expr_path(&mut self, path: &'ast ExprPath) {
        if role(&path.path).as_deref() == Some("Button") {
            self.found(path.span());
        }
    }

    fn visit_expr_macro(&mut self, item: &'ast ExprMacro) {
        self.visit_macro(&item.mac);
    }

    /// What is in `vec![…]` and others that take expressions.
    fn visit_macro(&mut self, item: &'ast syn::Macro) {
        let list = Punctuated::<Expr, Token![,]>::parse_terminated;
        if let Ok(list) = item.parse_body_with(list) {
            let mut inner = Finder {
                function: self.function.clone(),
                has_tooltip: self.has_tooltip,
                found: std::mem::take(&mut self.found),
            };
            list.iter().for_each(|of| inner.visit_expr(of));
            self.found = inner.found;
        }
    }
}

fn ends_with(function: &Expr, of: &str, name: &str) -> bool {
    let Expr::Path(path) = function else {
        return false;
    };
    let mut names = path.path.segments.iter().rev().map(|it| &it.ident);
    names.next().is_some_and(|it| it == name)
        && names.next().is_some_and(|it| it == of)
}

/// `X` of `Role::X`.
fn role(path: &Path) -> Option<String> {
    let mut names = path.segments.iter().rev().map(|it| &it.ident);
    let name = names.next()?;
    (names.next()? == "Role").then(|| name.to_string())
}

fn hears_clicks(call: &ExprMethodCall) -> bool {
    let is_click = |arg: &Expr| {
        matches!(arg, Expr::Path(path)
            if path.path.segments.last().is_some_and(|it| it.ident == "Click"))
    };
    call.method == "on_click"
        || call.method.to_string().starts_with("on_event")
            && call.args.first().is_some_and(is_click)
}

/// Whether a role other than that of a button is named in `expr`.
fn sets_role(expr: &Expr) -> bool {
    names_role(expr, |role| role != "Button")
}

fn names_button(expr: &Expr) -> bool {
    names_role(expr, |role| role == "Button")
}

fn names_role(expr: &Expr, is_one: fn(&str) -> bool) -> bool {
    struct Roles(bool, fn(&str) -> bool);
    impl<'ast> Visit<'ast> for Roles {
        fn visit_expr_path(&mut self, path: &'ast ExprPath) {
            self.0 |= role(&path.path).is_some_and(|role| self.1(&role));
        }

        /// Children have roles of their own.
        fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
            if !call.method.to_string().starts_with("children") {
                visit::visit_expr_method_call(self, call);
            }
        }
    }
    let mut roles = Roles(false, is_one);
    roles.visit_expr(expr);
    roles.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare(body: &str) -> usize {
        let source = Source::parse(
            "a.rs".into(),
            &format!("fn view() -> impl View {{ {body} }}"),
        );
        without_tooltip(&source.unwrap()).len()
    }

    #[test]
    fn a_button_without_a_tooltip_is_found() {
        for body in [
            "Button::new().on_click(f)",
            "floem::views::Button::new()",
            "let button = Button::new().style(s); wrap(button)",
            "Label::new(a).semantics(|node| node.set_role(Role::Button))",
            "Label::new(a).accessible_role(accesskit::Role::Button)",
            "vec![Button::new().on_click(f).into_any()]",
            "move || list.map(|_| Button::new())",
            "Label::new(a).on_click(f).style(s)",
            "Label::new(a).on_event_stop(listener::Click, f)",
            "Label::new(a).on_click(f).accessible_role(Role::Button)",
        ] {
            assert_eq!(bare(body), 1, "{body}");
        }
    }

    #[test]
    fn a_button_with_a_tooltip_is_not() {
        for body in [
            "Button::new().does(a, theme).on_click(f)",
            "Button::new().on_click(f).tip(a).style(s)",
            "Label::new(a).semantics(|node| node.set_role(Role::Button)).does(a, config)",
            "tooltip_label(config, Button::new().on_click(f), a)",
            "Tooltip::new(Label::new(a).accessible_role(Role::Button), tip)",
            "vec![Button::new().does(a, theme).into_any()]",
            "Label::new(a).does(a, config).on_click(f)",
            "Label::new(a).accessible_role(Role::Link).on_click(f)",
            "Label::new(a).on_event_stop(listener::PointerDown, f)",
        ] {
            assert_eq!(bare(body), 0, "{body}");
        }
    }

    #[test]
    fn the_tooltip_of_a_button_is_not_that_of_one_in_it() {
        let inner = "Button::new().children((Button::new(), text)).does(a, theme)";
        assert_eq!(bare(inner), 1);
        assert_eq!(bare("Stack::new().children(Button::new()).tip(a)"), 1);
    }

    #[test]
    fn a_row_made_of_a_button_is_none() {
        let row =
            "Button::new().semantics(|node| node.set_role(Role::ListBoxOption))";
        assert_eq!(bare(row), 0);
        let child =
            "Button::new().children(Label::new(a).accessible_role(Role::Image))";
        assert_eq!(bare(child), 1, "the role is that of what is in it");
    }

    #[test]
    fn the_buttons_of_a_function_are_counted() {
        let source = Source::parse(
            "a.rs".into(),
            "fn a() { Button::new(); Button::new(); } fn b() { Button::new(); }
             #[cfg(test)] mod tests { fn c() { Button::new(); } }",
        );
        let found = without_tooltip(&source.unwrap());
        let found: Vec<_> = found
            .iter()
            .map(|bare| (bare.function.as_str(), bare.number))
            .collect();
        assert_eq!(found, [("a", 1), ("a", 2), ("b", 1)]);
    }
}
