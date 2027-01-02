use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, SharedString,
    TestAppContext, VisualTestContext, WindowOptions, px, size,
};
use serde_json::{Value, json};

use super::{PageItem, SchemaForm, Shape, description_of, label_of, shape_of};

struct Test {
    form: Entity<SchemaForm>,
    window: AnyWindowHandle,
}

fn open(schema: Value, given: Option<Value>, cx: &mut TestAppContext) -> Test {
    cx.update(ui::start_kit);
    let made = std::rc::Rc::new(std::cell::RefCell::new(None));
    let opening = cx.update(|cx| {
        let made = made.clone();
        gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
            let form = cx.new(|cx| {
                SchemaForm::new("form", &schema, given.as_ref(), window, cx)
            });
            *made.borrow_mut() = Some(form.clone());
            form
        })
    });
    cx.run_until_parked();
    drop(opening);
    let form = made.borrow_mut().take().unwrap();
    let window = *cx.windows().last().unwrap();
    // All fields fit, so that each can be clicked.
    VisualTestContext::from_window(window, cx)
        .simulate_resize(size(px(1000.), px(4000.)));
    let test = Test { form, window };
    test.draw(cx);
    test
}

impl Test {
    fn draw(&self, cx: &mut TestAppContext) {
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(self.window, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
    }

    fn click(&self, id: &str, cx: &mut TestAppContext) {
        let id = SharedString::from(id.to_string());
        cx.update_window(self.window, |_, window, cx| window.click(id, cx))
            .unwrap();
        self.draw(cx);
    }

    /// Writes over what is in the field.
    fn write(&self, id: &str, text: &str, cx: &mut TestAppContext) {
        self.click(id, cx);
        cx.update_window(self.window, |_, window, cx| {
            window.press("cmd-a", cx);
            window.press("backspace", cx);
            window.input(text, cx);
        })
        .unwrap();
        self.draw(cx);
    }

    fn choose(&self, id: &str, label: &str, cx: &mut TestAppContext) {
        self.click(id, cx);
        let mut cx = VisualTestContext::from_window(self.window, cx);
        let found = cx.update(|window, _| {
            let found = window.find_all_by_label(label);
            found.last().unwrap().bounds()
        });
        cx.simulate_click(found.center(), Modifiers::default());
        self.draw(&mut cx);
    }

    fn count(&self, id: &str, cx: &mut TestAppContext) -> usize {
        let id = SharedString::from(id.to_string());
        cx.update_window(self.window, |_, window, _| window.find_all(id).len())
            .unwrap()
    }

    fn value(&self, cx: &TestAppContext) -> Option<Value> {
        cx.read(|cx| self.form.read(cx).value(cx))
    }

    fn unusable(&self, cx: &TestAppContext) -> Option<String> {
        cx.read(|cx| self.form.read(cx).unusable(cx))
    }
}

fn object(properties: &Value) -> Value {
    json!({ "type": "object", "properties": properties })
}

/// One field of each kind, with a value.
fn all_kinds() -> (Value, Value) {
    let schema = object(&json!({
        "text": { "type": "string" },
        "long": { "type": "string", "contentMediaType": "text/markdown" },
        "whole": { "type": "integer", "minimum": 1, "maximum": 10 },
        "number": { "type": "number" },
        "choice": { "enum": ["a", "b", 3] },
        "flag": { "type": "boolean", "default": true },
        "tools": { "type": "array", "items": { "enum": ["x", "y"] }, "uniqueItems": true },
        "texts": { "type": "array", "items": { "type": "string" } },
        "pages": { "type": "array", "items": object(&json!({ "page": { "$ref": "#/$defs/t" } })) },
        "headers": { "type": "object", "additionalProperties": { "anyOf": [
            { "type": "string" },
            { "type": "object", "properties": { "variable": { "type": "string" } },
                "required": ["variable"] }
        ] } },
        "any": {}
    }));
    let mut schema = schema;
    schema["$defs"] = json!({ "t": { "type": "string" } });
    let value = json!({
        "text": "", "long": "one\ntwo", "whole": 5, "number": 0.5, "choice": 3,
        "flag": false, "tools": ["y", "x"], "texts": ["a", ""],
        "pages": [{ "page": "a.mdx", "more": { "deep": [null] } }],
        "headers": { "A": "b", "C": { "variable": "D", "odd": 1 }, "E": 7 },
        "any": { "x": [1, "{{y}}"] },
        "unknown": { "nobody": "knows" }
    });
    (schema, value)
}

#[gpui_kit::test]
fn what_is_not_touched_comes_back_the_same(cx: &mut TestAppContext) {
    let (schema, value) = all_kinds();
    let test = open(schema.clone(), Some(value.clone()), cx);
    assert_eq!(test.value(cx), Some(value.clone()));
    // A change of one field leaves the rest, also what the schema does not know.
    test.write("form/text", "new", cx);
    let mut expected = value;
    expected["text"] = json!("new");
    assert_eq!(test.value(cx), Some(expected));
    assert_eq!(test.count("form/unknown", cx), 1);
    assert_eq!(test.count("form/headers/E", cx), 1);

    // Nothing filled in is nothing said.
    let test = open(schema, None, cx);
    assert_eq!(test.value(cx), Some(json!({})));
}

#[gpui_kit::test]
fn a_value_that_does_not_fit_is_shown_as_json(cx: &mut TestAppContext) {
    let (schema, _) = all_kinds();
    let value = json!({ "text": 5, "whole": "x", "choice": "z", "flag": "yes",
        "tools": ["z"], "texts": {}, "pages": 1, "headers": [] });
    let test = open(schema, Some(value.clone()), cx);
    assert_eq!(test.value(cx), Some(value));
    test.write("form/choice", "\"a\"", cx);
    assert_eq!(test.value(cx).unwrap()["choice"], json!("a"));
}

#[gpui_kit::test]
fn each_kind_of_a_field_gives_its_json(cx: &mut TestAppContext) {
    let (mut schema, _) = all_kinds();
    schema["required"] = json!(["whole"]);
    let test = open(schema, None, cx);
    test.write("form/text", "t", cx);
    test.write("form/long", "l", cx);
    test.write("form/whole", "7", cx);
    test.write("form/number", "1.5", cx);
    test.choose("form/choice", "b", cx);
    // It is on without being said.
    test.click("form/flag", cx);
    test.click("form/tools/y", cx);
    test.click("form/tools/x", cx);
    test.click("form/texts+", cx);
    test.write("form/texts/0", "first", cx);
    test.click("form/pages+", cx);
    test.write("form/pages/0/page", "p.mdx", cx);
    test.click("form/headers+", cx);
    test.write("form/headers#0", "Accept", cx);
    test.write("form/headers/Accept", "text", cx);
    test.click("form/headers+", cx);
    test.write("form/headers#1", "Token", cx);
    test.choose("form/headers/Token?", "Variable", cx);
    test.write("form/headers/Token/variable", "NAME", cx);
    test.write("form/any", "[1]", cx);
    let expected = json!({
        "text": "t", "long": "l", "whole": 7, "number": 1.5, "choice": "b", "flag": false,
        "tools": ["x", "y"], "texts": ["first"], "pages": [{ "page": "p.mdx" }],
        "headers": { "Accept": "text", "Token": { "variable": "NAME" } }, "any": [1]
    });
    assert_eq!(test.value(cx), Some(expected));
    assert_eq!(test.unusable(cx), None);

    // And back to nothing.
    test.click("form/texts-0", cx);
    test.click("form/headers-1", cx);
    test.click("form/headers-0", cx);
    test.choose("form/choice", "Not said", cx);
    test.write("form/any", "", cx);
    let value = test.value(cx).unwrap();
    for gone in ["texts", "headers", "choice", "any"] {
        assert_eq!(value.get(gone), None, "{gone}");
    }
}

#[gpui_kit::test]
fn what_is_no_value_is_told_and_does_not_replace_the_last_one(
    cx: &mut TestAppContext,
) {
    let (schema, value) = all_kinds();
    let test = open(schema, Some(value.clone()), cx);
    test.write("form/any", "{ \"x\": ", cx);
    assert!(test.unusable(cx).unwrap().contains("not JSON"));
    assert_eq!(test.count("form/any!", cx), 1);
    assert_eq!(test.value(cx).unwrap()["any"], value["any"]);
    test.write("form/any", "5", cx);
    assert_eq!(test.unusable(cx), None);
    assert_eq!(test.count("form/any!", cx), 0);

    test.click("form/headers+", cx);
    assert_eq!(test.unusable(cx).as_deref(), Some("A name is missing"));
    test.write("form/headers#3", "A", cx);
    assert_eq!(test.unusable(cx).as_deref(), Some("A is there twice"));
    // What is not yet a number stays, so that the check can say it. Letters the field does not take.
    test.write("form/number", "-", cx);
    assert_eq!(test.value(cx).unwrap()["number"], json!("-"));
}

#[gpui_kit::test]
fn a_problem_is_at_the_closest_field(cx: &mut TestAppContext) {
    let (schema, value) = all_kinds();
    let test = open(schema, Some(value), cx);
    let places = [
        "",
        "text",
        "pages/0/page",
        "headers/C",
        "headers/Z",
        "any/x/1",
    ];
    let problems = places.map(|it| (it.to_string(), format!("wrong {it}")));
    test.form
        .update(cx, |form, cx| form.set_problems(problems.to_vec(), cx));
    test.draw(cx);
    for (id, count) in [
        ("form/!", 1),
        ("form/text!", 1),
        ("form/pages!", 0),
        ("form/pages/0!", 0),
        ("form/pages/0/page!", 1),
        ("form/headers/C!", 1),
        // Of one that is not there.
        ("form/headers!", 1),
        ("form/any!", 1),
        ("form/whole!", 0),
    ] {
        assert_eq!(test.count(id, cx), count, "{id}");
    }
}

#[test]
fn a_field_says_its_limits_and_what_holds_without_it() {
    let said = |schema: Value| description_of(&schema);
    assert_eq!(
        said(
            json!({ "description": "How long", "minimum": 1, "maximum": 5, "default": 3 })
        ),
        "How long, 1 to 5, 3 when it is not said"
    );
    assert_eq!(said(json!({ "exclusiveMinimum": 0 })), "more than 0");
    assert_eq!(said(json!({ "minimum": 2 })), "at least 2");
    assert_eq!(said(json!({ "default": false })), "no when it is not said");
    assert_eq!(label_of("max_cost_usd"), "Max cost USD");
    let tree = json!({ "type": "object", "properties": { "a": { "$ref": "#" } } });
    assert!(shape_of(&tree, &tree) == Shape::Fields);
}

fn named(name: &str, title: &str, project: Option<&str>) -> PageItem {
    PageItem::from(page::NamedPage {
        name: name.into(),
        title: title.into(),
        project: project.map(str::to_string),
    })
}

/// Required, in a list and with a name, all are chosen from the same pages.
#[gpui_kit::test]
fn a_page_is_chosen_wherever_it_is(cx: &mut TestAppContext) {
    let page = json!({ "type": "string", "format": "page" });
    let mut schema = object(&json!({
        "one": page, "other": page, "gone": page,
        "more": { "type": "array", "items": page },
        "deep": object(&json!({ "page": page }))
    }));
    schema["required"] = json!(["one"]);
    let given = json!({ "gone": "old.mdx" });
    let test = open(schema, Some(given.clone()), cx);
    // Before the pages are read, and a page that is no more stays as it was written.
    assert_eq!(test.value(cx), Some(given));
    let pages = [
        named("testing.mdx", "Testing", None),
        named("projects/Shop/testing.mdx", "Testing", Some("Shop")),
    ];
    cx.update_window(test.window, |_, window, cx| {
        test.form.update(cx, |form, cx| {
            form.known.pages = pages.to_vec();
            form.node.set_pages(&pages, window, cx);
        });
    })
    .unwrap();
    test.choose("form/one", "Testing", cx);
    test.choose("form/other", "Shop: Testing", cx);
    test.click("form/more+", cx);
    test.choose("form/more/0", "Shop: Testing", cx);
    test.choose("form/deep/page", "Testing", cx);
    let expected = json!({ "one": "testing.mdx", "other": "projects/Shop/testing.mdx",
        "gone": "old.mdx", "more": ["projects/Shop/testing.mdx"],
        "deep": { "page": "testing.mdx" } });
    assert_eq!(test.value(cx), Some(expected));
}
