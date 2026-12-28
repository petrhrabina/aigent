//! How the width of the window is divided among its columns: the left panels, the agent, the
//! centre with the editors and the bottom panels, and the right panels.

use app_types::panel::AgentColumn;

/// The least width of the centre, which the other columns give way to.
pub(crate) const CENTRE_MIN_WIDTH: f64 = 300.0;
/// The least width of the agent's column.
pub(crate) const AGENT_MIN_WIDTH: f64 = 280.0;
/// The least width of the left and of the right panels.
pub(crate) const SIDE_MIN_WIDTH: f64 = 150.0;

/// Where the agent's column is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AgentPlace {
    Hidden,
    /// Between the left panels and the centre, this wide.
    Column(f64),
    /// In the place of the centre, which is hidden.
    Centre,
}

/// The widths of the columns that are shown. The centre has the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Columns {
    pub left: Option<f64>,
    pub agent: AgentPlace,
    pub right: Option<f64>,
}

impl Columns {
    /// Divides `available`, from the widths the user set for the panels shown.
    ///
    /// Without the space for all, the agent's column shrinks first, then the right panels and
    /// then the left ones, each to its least width. When that is not enough, the agent's column
    /// gives way: it is hidden, and while the agent has the focus it is in the centre's place.
    pub(crate) fn fit(
        available: f64,
        left: Option<f64>,
        agent: AgentColumn,
        agent_maximized: bool,
        agent_focused: bool,
        right: Option<f64>,
    ) -> Columns {
        let least = |side: Option<f64>| side.map_or(0.0, |_| SIDE_MIN_WIDTH);
        // Before the window has a size every width is as set.
        let has_size = available > 0.0;
        let agent_fits = !has_size
            || CENTRE_MIN_WIDTH + AGENT_MIN_WIDTH + least(left) + least(right)
                <= available;
        let in_column = agent.shown && !agent_maximized && agent_fits;

        let mut agent_width = if in_column { agent.width } else { 0.0 };
        let (mut left, mut right) = (left, right);
        if has_size {
            let wanted = CENTRE_MIN_WIDTH
                + agent_width
                + left.unwrap_or(0.0)
                + right.unwrap_or(0.0);
            let mut missing = (wanted - available).max(0.0);
            let mut shrink = |width: &mut f64, least: f64| {
                let taken = missing.min((*width - least).max(0.0));
                *width -= taken;
                missing -= taken;
            };
            if in_column {
                shrink(&mut agent_width, AGENT_MIN_WIDTH);
            }
            for width in [&mut right, &mut left].into_iter().flatten() {
                shrink(width, SIDE_MIN_WIDTH);
            }
        }

        let agent = if in_column {
            AgentPlace::Column(agent_width)
        } else if agent.shown && (agent_maximized || agent_focused) {
            AgentPlace::Centre
        } else {
            AgentPlace::Hidden
        };
        Columns { left, agent, right }
    }
}

#[cfg(test)]
mod tests {
    use app_types::panel::AgentColumn;

    use super::{
        AGENT_MIN_WIDTH, AgentPlace, CENTRE_MIN_WIDTH, Columns, SIDE_MIN_WIDTH,
    };

    const SHOWN: AgentColumn = AgentColumn {
        width: 480.0,
        shown: true,
    };

    fn fit(available: f64, left: Option<f64>, right: Option<f64>) -> Columns {
        Columns::fit(available, left, SHOWN, false, false, right)
    }

    #[test]
    fn a_wide_window_has_every_column_as_wide_as_it_was_set() {
        for available in [1600.0, 0.0] {
            assert_eq!(
                fit(available, Some(250.0), Some(350.0)),
                Columns {
                    left: Some(250.0),
                    agent: AgentPlace::Column(480.0),
                    right: Some(350.0),
                },
                "{available}"
            );
        }
    }

    #[test]
    fn the_agent_shrinks_first_then_the_right_then_the_left() {
        assert_eq!(
            fit(1300.0, Some(250.0), Some(350.0)).agent,
            AgentPlace::Column(400.0)
        );
        assert_eq!(
            fit(1100.0, Some(250.0), Some(350.0)),
            Columns {
                left: Some(250.0),
                agent: AgentPlace::Column(AGENT_MIN_WIDTH),
                right: Some(270.0),
            }
        );
        assert_eq!(
            fit(900.0, Some(250.0), Some(350.0)),
            Columns {
                left: Some(170.0),
                agent: AgentPlace::Column(AGENT_MIN_WIDTH),
                right: Some(SIDE_MIN_WIDTH),
            }
        );
    }

    #[test]
    fn the_agent_gives_way_when_the_centre_would_get_too_narrow() {
        assert_eq!(
            fit(729.0, Some(250.0), None),
            Columns {
                left: Some(250.0),
                agent: AgentPlace::Hidden,
                right: None,
            }
        );
        // Focused, it is in the place of the centre.
        let focused = Columns::fit(729.0, Some(250.0), SHOWN, false, true, None);
        assert_eq!(focused.agent, AgentPlace::Centre);
    }

    #[test]
    fn the_centre_keeps_its_least_width_in_every_window_that_can_give_it() {
        for available in 600..2000 {
            let available = f64::from(available);
            let columns = fit(available, Some(400.0), Some(500.0));
            let agent = match columns.agent {
                AgentPlace::Column(width) => width,
                AgentPlace::Hidden | AgentPlace::Centre => 0.0,
            };
            let sides = columns.left.unwrap() + columns.right.unwrap();
            assert!(
                available - sides - agent >= CENTRE_MIN_WIDTH,
                "{available}: {columns:?}"
            );
        }
    }

    #[test]
    fn a_maximized_agent_is_in_the_centre_and_a_hidden_one_nowhere() {
        let maximized = Columns::fit(1600.0, Some(250.0), SHOWN, true, false, None);
        assert_eq!(maximized.agent, AgentPlace::Centre);
        let hidden = AgentColumn {
            shown: false,
            ..SHOWN
        };
        for (maximized, focused) in [(false, true), (true, true), (true, false)] {
            let columns =
                Columns::fit(1600.0, None, hidden, maximized, focused, None);
            assert_eq!(columns.agent, AgentPlace::Hidden);
        }
    }
}
