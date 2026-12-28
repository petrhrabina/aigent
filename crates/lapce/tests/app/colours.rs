//! What only a colour tells, read from a picture of the window, in a dark and a light theme.

use bridge::fake_bridge::script::Stored;
use lapce::config::color::LapceColor;

use crate::{
    agent::prompt,
    driver::{Fixture, Lapce, bounds, find_node, has_node, nodes, subtree},
    projects::{folder, with_projects},
    tests::{Screenshot, close, open_confirmed, theme_colour_over},
    threads::{fixture, open_ready},
};

pub type Rect = (f64, f64, f64, f64);

fn with_theme(fixture: Fixture, theme: &str) -> Fixture {
    fixture.settings(&format!("[core]\ncolor-theme = \"{theme}\"\n"))
}

/// An opaque colour of the theme.
fn colour(lapce: &Lapce, name: &'static str) -> [u8; 3] {
    theme_colour_over(lapce, name, 1.0, [0; 3])
}

/// How many pixels in `place` have `colour`, more or less by `by` in each channel.
pub fn count(image: &Screenshot, place: Rect, colour: [u8; 3], by: u8) -> usize {
    let (x, y, width, height) = place;
    let rows = 0..height as usize;
    let points = rows.flat_map(|row| {
        (0..width as usize).map(move |column| (x + column as f64, y + row as f64))
    });
    points
        .filter_map(|(x, y)| image.at(x, y))
        .filter(|of| of.iter().zip(colour).all(|(a, b)| a.abs_diff(b) <= by))
        .count()
}

/// Where the first node with this start is.
pub fn place(outline: &str, node: &str) -> Rect {
    find_node(outline, node)
        .and_then(bounds)
        .unwrap_or_else(|| panic!("no {node}:\n{outline}"))
}

fn run(lapce: &mut Lapce, text: &str, shown: &str) -> String {
    prompt(lapce, text);
    lapce.wait_for(shown, |o| {
        o.contains(shown) && has_node(o, "Label value=\"Ready\"")
    })
}

fn the_use_warns(theme: &str) {
    let mut lapce = Lapce::start(with_theme(fixture(|_| Stored::default()), theme));
    open_ready(&mut lapce);
    let colours = [
        LapceColor::EDITOR_LINK,
        LapceColor::LAPCE_WARN,
        LapceColor::LAPCE_ERROR,
    ]
    .map(|name| colour(&lapce, name));
    for (percent, expected) in [(79, 0), (80, 1), (99, 1), (100, 2)] {
        let outline = run(
            &mut lapce,
            &format!("+usage:{percent}"),
            &format!("({percent}%)"),
        );
        let (x, y, width, height) = place(&outline, "ProgressIndicator \"Context");
        let image = Screenshot::take(&mut lapce);
        let found = image.at(x + width * 0.3, y + height / 2.0).unwrap();
        assert!(
            close(found, colours[expected]),
            "{theme}, {percent} %: {found:?}, not {:?}",
            colours[expected]
        );
    }

    // 64 % of the week: between the colour of a warning and that of an error, a gap after it.
    let outline = lapce.snapshot();
    let ring = place(&outline, "ProgressIndicator \"Weekly limit");
    let [_, warning, error] = colours;
    let part = 0.64 * 2.0 - 1.0;
    let mixed = std::array::from_fn(|at| {
        let (from, to) = (f64::from(warning[at]), f64::from(error[at]));
        (from + (to - from) * part).round() as u8
    });
    let image = Screenshot::take(&mut lapce);
    let half = |left: bool| {
        let (x, y, width, height) = ring;
        let from = if left { x } else { x + width / 2.0 };
        (from, y, width / 2.0, height / 2.0)
    };
    let (right, left) = (
        count(&image, half(false), mixed, 6),
        count(&image, half(true), mixed, 6),
    );
    assert!(right >= 8, "{theme}: the used part has {right} pixels");
    // The upper left quarter is after 75 %.
    assert!(left <= 2, "{theme}: the free part has {left} pixels");
}

pub fn the_use_of_the_context_and_the_account_warns_in_a_dark_theme() {
    the_use_warns("One Dark");
}

pub fn the_use_of_the_context_and_the_account_warns_in_a_light_theme() {
    the_use_warns("Aigent Light");
}

fn the_tab_is_tinted(theme: &str) {
    let fixture = fixture(|fixture| {
        Stored::default().thread(&folder(fixture, "one"), "first", "a thread of one")
    });
    let mut lapce = Lapce::start(with_projects(with_theme(fixture, theme)));
    let row = "TreeItem \"a thread of one (idle)\"";
    lapce.wait_for("the thread", |o| has_node(o, row));
    lapce.click_node(row);
    lapce.wait_for("it is loaded", |o| {
        has_node(o, "Tab \"one (idle)\"") && has_node(o, "Label value=\"Ready\"")
    });
    let states = [
        ("waiting", LapceColor::LAPCE_WARN),
        ("failed", LapceColor::LAPCE_ERROR),
    ];
    // How much of the tab has the colour of each state.
    let measure = |lapce: &mut Lapce, state: &str| {
        lapce.settle();
        let tab = place(&lapce.snapshot(), &format!("Tab \"one ({state})\""));
        let of = states.map(|(_, name)| colour(lapce, name));
        let image = Screenshot::take(lapce);
        (tab.2, of.map(|colour| count(&image, tab, colour, 3)))
    };
    let (width, idle) = measure(&mut lapce, "idle");
    let line = width as usize / 2;
    assert!(idle.iter().all(|of| *of < line), "{theme}: {idle:?}");
    for (at, (what, state)) in [("+permission", "waiting"), ("+fail", "failed")]
        .into_iter()
        .enumerate()
    {
        prompt(&mut lapce, what);
        let tab = format!("Tab \"one ({state})\"");
        lapce.wait_for(state, |o| has_node(o, &tab));
        let (_, found) = measure(&mut lapce, state);
        assert!(found[at] >= line, "{theme}, {state}: {found:?} of {width}");
        assert!(
            found[1 - at] < line,
            "{theme}, {state}: {found:?} of {width}"
        );
        if state == "waiting" {
            lapce.press_key("Escape", &[]);
            lapce.wait_for("the end", |o| has_node(o, "Label value=\"Ready\""));
        }
    }
}

pub fn a_window_tab_has_the_colour_of_its_state_in_a_dark_theme() {
    the_tab_is_tinted("One Dark");
}

pub fn a_window_tab_has_the_colour_of_its_state_in_a_light_theme() {
    the_tab_is_tinted("Aigent Light");
}

fn lines_are_coloured(theme: &str) {
    let fixture = fixture(|_| Stored::default()).file("a.txt", "one\ntwo\n");
    let mut lapce = Lapce::start(with_theme(fixture, theme));
    open_ready(&mut lapce);
    run(&mut lapce, "+edit:a.txt +chunks:1", "1 file changed");
    lapce.click_node("Button \"1 step\"");
    let outline = lapce.wait_for("the lines", |o| {
        nodes(o).any(|node| node.starts_with("Label value=\"+ one, edited"))
    });
    let image = Screenshot::take(&mut lapce);
    let code = colour(&lapce, LapceColor::EDITOR_BACKGROUND);
    let diff = place(&outline, "Group \"Diff\"");
    for (line, name) in [
        ("Label value=\"- one\"", LapceColor::LAPCE_ERROR),
        (
            "Label value=\"+ one, edited",
            LapceColor::SOURCE_CONTROL_ADDED,
        ),
    ] {
        let (_, y, _, height) = place(&outline, line);
        let found = image.at(diff.0 + diff.2 - 12.0, y + height / 2.0).unwrap();
        let expected = theme_colour_over(&lapce, name, 0.16, code);
        assert!(!close(expected, code), "{theme}: {expected:?} and {code:?}");
        assert!(
            close(found, expected),
            "{theme}, {line}: {found:?}, not {expected:?}"
        );
    }

    // The last line of the output is red.
    run(&mut lapce, "+output:3 +chunks:1", "chunk 0");
    lapce.wait_for("its step", |o| o.matches("Button \"1 step\"").count() == 2);
    lapce.run_command("Agent: Toggle Steps");
    lapce.wait_for("the command", |o| has_node(o, "Button \"seq\""));
    lapce.scroll_into_view("Button \"seq\"");
    lapce.click_node("Button \"seq\"");
    lapce.wait_for("its output", |o| o.contains("line 1\\nline 2\\nline 3"));
    lapce.click_node("Button \"Jump to Latest\"");
    lapce.settle();
    let outline = lapce.snapshot();
    let (x, y, width, height) = place(&outline, "Label value=\"line 1");
    let image = Screenshot::take(&mut lapce);
    let red = colour(&lapce, LapceColor::LAPCE_ERROR);
    let row = height / 3.0;
    let in_row = |at: f64| count(&image, (x, y + row * at, width, row), red, 40);
    assert!(in_row(2.0) > 5, "{theme}: {} red pixels", in_row(2.0));
    assert!(
        in_row(0.0) == 0 && in_row(1.0) < 3,
        "{theme}: the others are not"
    );
}

pub fn changed_lines_and_output_are_coloured_in_a_dark_theme() {
    lines_are_coloured("One Dark");
}

pub fn changed_lines_and_output_are_coloured_in_a_light_theme() {
    lines_are_coloured("Aigent Light");
}

fn chosen_lines_are_marked(theme: &str) {
    let text = "```text [notes.txt] {2}\none\ntwo\nthree\n```\n";
    let fixture = with_theme(Fixture::new().file("a.md", text), theme);
    let mut lapce = Lapce::start(fixture);
    open_confirmed(&mut lapce, "a.md");
    lapce.run_command("Open Markdown Preview");
    let outline = lapce.wait_for("the code", |o| {
        subtree(o, "Group \"Preview a.md\"").is_some_and(|inside| {
            inside.iter().any(|node| node.contains("one\\ntwo\\nthree"))
        })
    });
    let inside = subtree(&outline, "Group \"Preview a.md\"").unwrap();
    let code = inside
        .iter()
        .find(|node| node.contains("one\\ntwo\\nthree"));
    let (x, y, width, height) = code.and_then(|node| bounds(node)).unwrap();
    let image = Screenshot::take(&mut lapce);
    // The line of the text with this number, right of its words.
    let at = |line: f64| {
        let y = y + height * (line - 0.5) / 3.0;
        image.at(x + width - 6.0, y).unwrap()
    };
    assert_eq!(at(1.0), at(3.0), "{theme}");
    let expected = theme_colour_over(&lapce, LapceColor::EDITOR_LINK, 0.16, at(1.0));
    assert!(!close(expected, at(1.0)), "{theme}: {expected:?}");
    let found = at(2.0);
    assert!(
        close(found, expected),
        "{theme}: {found:?}, not {expected:?}"
    );
}

pub fn the_chosen_lines_of_code_are_marked_in_a_dark_theme() {
    chosen_lines_are_marked("One Dark");
}

pub fn the_chosen_lines_of_code_are_marked_in_a_light_theme() {
    chosen_lines_are_marked("Aigent Light");
}
