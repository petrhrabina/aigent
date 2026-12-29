//! The buttons without a tooltip.
//!
//! A button is one that the kit makes ([`BUTTONS`]), and an element that is given `Role::Button`. Its
//! tooltip is `.tooltip(…)`, or another method that begins so, in the same chain of calls, also in the
//! closure of a `.when(…)` or a `.map(…)` there. What is around a button or in it has a tooltip of its own.

use proc_macro2::Span;
use syn::{
    Expr, ExprCall, ExprMethodCall, Item, Path, Token,
    punctuated::Punctuated,
    spanned::Spanned,
    visit::{self, Visit},
};

use crate::source::Source;

/// The components whose `new` makes a button.
const BUTTONS: [&str; 3] = ["Button", "DropdownButton", "Toggle"];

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
    found: Vec<Bare>,
}

impl Finder {
    fn found(&mut self, at: Span) {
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
        visit(self);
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
        let is_button = matches!(root, Expr::Call(call) if makes_button(call))
            || calls.iter().any(|call| gives_role(call));
        if is_button && !calls.iter().any(|call| gives_tooltip(call)) {
            self.found(root.span());
        }
        match root {
            // It is counted already, only what it is made of is left.
            Expr::Call(call) if makes_button(call) => {
                call.args.iter().for_each(|arg| self.visit_expr(arg));
            }
            root => self.visit_expr(root),
        }
        for call in calls.iter().rev() {
            call.args.iter().for_each(|arg| self.visit_expr(arg));
        }
    }

    /// One that nothing is called on.
    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if makes_button(call) {
            self.found(call.span());
        }
        visit::visit_expr_call(self, call);
    }

    /// What is in `vec![…]` and others that take expressions.
    fn visit_macro(&mut self, item: &'ast syn::Macro) {
        let list = Punctuated::<Expr, Token![,]>::parse_terminated;
        if let Ok(list) = item.parse_body_with(list) {
            let mut inner = Finder {
                function: self.function.clone(),
                found: std::mem::take(&mut self.found),
            };
            list.iter().for_each(|of| inner.visit_expr(of));
            self.found = inner.found;
        }
    }
}

fn makes_button(call: &ExprCall) -> bool {
    let Expr::Path(path) = &*call.func else {
        return false;
    };
    let mut names = path.path.segments.iter().rev().map(|it| &it.ident);
    names.next().is_some_and(|it| it == "new")
        && names
            .next()
            .is_some_and(|it| BUTTONS.iter().any(|name| it == name))
}

/// `.role(Role::Button)`.
fn gives_role(call: &ExprMethodCall) -> bool {
    let is_button = |path: &Path| {
        let mut names = path.segments.iter().rev().map(|it| &it.ident);
        names.next().is_some_and(|it| it == "Button")
            && names.next().is_some_and(|it| it == "Role")
    };
    let mut args = call.args.iter();
    call.method == "role"
        && args.any(|arg| matches!(arg, Expr::Path(it) if is_button(&it.path)))
}

fn gives_tooltip(call: &ExprMethodCall) -> bool {
    if call.method.to_string().starts_with("tooltip") {
        return true;
    }
    let is_step =
        call.method == "map" || call.method.to_string().starts_with("when");
    is_step
        && call.args.iter().any(|arg| match arg {
            Expr::Closure(closure) => ends_with_tooltip(&closure.body),
            _ => false,
        })
}

/// Whether the closure `|this| this.tooltip(…)` gives one to what it has got.
fn ends_with_tooltip(body: &Expr) -> bool {
    match body {
        Expr::MethodCall(call) => {
            gives_tooltip(call) || ends_with_tooltip(&call.receiver)
        }
        Expr::Block(block) => match block.block.stmts.last() {
            Some(syn::Stmt::Expr(last, None)) => ends_with_tooltip(last),
            _ => false,
        },
        Expr::If(choice) => {
            let in_block = |block: &syn::Block| match block.stmts.last() {
                Some(syn::Stmt::Expr(last, None)) => ends_with_tooltip(last),
                _ => false,
            };
            let other = choice.else_branch.as_ref();
            in_block(&choice.then_branch)
                && other.is_some_and(|(_, other)| ends_with_tooltip(other))
        }
        Expr::Match(choice) => {
            choice.arms.iter().all(|arm| ends_with_tooltip(&arm.body))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare(body: &str) -> usize {
        let source = Source::parse(
            "a.rs".into(),
            &format!("fn view() -> impl IntoElement {{ {body} }}"),
        );
        without_tooltip(&source.unwrap()).len()
    }

    #[test]
    fn a_button_without_a_tooltip_is_found() {
        for body in [
            "Button::new(a)",
            "Button::new(a).ghost().on_click(f)",
            "gpui_kit::component::button::Button::new(a).icon(b)",
            "let button = Button::new(a).label(b); wrap(button)",
            "vec![Button::new(a).on_click(f).into_any_element()]",
            "move || list.map(|_| Button::new(a))",
            "DropdownButton::new(a).button(b)",
            "Toggle::new(a).label(b)",
            "div().id(a).role(Role::Button).on_click(f)",
            "Button::new(a).when(b, |this| this.child(c.tooltip(d)))",
            "Button::new(a).on_click(|_, _, _| b.tooltip(c))",
            "Button::new(a).map(|this| if b { this.tooltip(c) } else { this })",
        ] {
            assert_eq!(bare(body), 1, "{body}");
        }
    }

    #[test]
    fn a_button_with_a_tooltip_is_not() {
        for body in [
            "Button::new(a).tooltip(b).on_click(f)",
            "Button::new(a).on_click(f).tooltip_with_action(b, &C, None)",
            "div().role(Role::Button).tooltip(|window, cx| b)",
            "vec![Button::new(a).tooltip(b).into_any_element()]",
            "Button::new(a).map(|this| this.icon(b).tooltip(c))",
            "Button::new(a).map(|this| match b { true => this.tooltip(c), _ => this.tooltip(d) })",
            "Button::new(a).map(|this| if b { this.tooltip(c) } else { this.icon(d).tooltip(e) })",
            "div().id(a).on_click(f)",
            "div().role(Role::Link).on_click(f)",
        ] {
            assert_eq!(bare(body), 0, "{body}");
        }
    }

    #[test]
    fn what_is_around_a_button_does_not_speak_for_it() {
        assert_eq!(bare("div().tooltip(a).child(Button::new(b).icon(c))"), 1);
        let inner = "Button::new(a).tooltip(b).child(Button::new(c))";
        assert_eq!(bare(inner), 1);
    }

    #[test]
    fn the_buttons_of_a_function_are_counted() {
        let source = Source::parse(
            "a.rs".into(),
            "fn a() { Button::new(x); Button::new(x); } fn b() { Button::new(x); }
             #[cfg(test)] mod tests { fn c() { Button::new(x); } }",
        );
        let found = without_tooltip(&source.unwrap());
        let found: Vec<_> = found
            .iter()
            .map(|bare| (bare.function.as_str(), bare.number))
            .collect();
        assert_eq!(found, [("a", 1), ("a", 2), ("b", 1)]);
    }
}
