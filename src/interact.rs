//! What an interaction does to its window: the input events, how the host
//! paces them, the modifiers held afterwards, and the reply. Needs no iced
//! program: the widget inventory comes in through `nodes`, read only by the
//! interactions that look at widgets.

use std::time::Duration;

use iced::keyboard::Modifiers;
use iced::{Event, Point, mouse, window};

use crate::keys::{key_down_events, key_events, key_up_events};
use crate::protocol::Interaction;
use crate::reply::Reply;
use crate::target::{self, Node};

/// The events an interaction delivers and what it answers.
#[derive(Debug)]
pub(crate) struct Plan {
    pub(crate) events: Vec<Event>,
    pub(crate) pacing: Pacing,
    /// The modifiers `keydown` holds afterwards.
    pub(crate) held: Modifiers,
    pub(crate) reply: Reply,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Pacing {
    /// One after another, then the loop settles once (keys, typing, drop).
    Batch,
    /// `ZERO`: the loop settles after each event; otherwise it runs until event `i` is `interval * i` after the start.
    Pointer(Duration),
}

/// What `interaction` does, with `held` modifiers and the window's `cursor`;
/// `nodes` is the window's widget inventory, built only when needed.
pub(crate) fn plan(
    interaction: Interaction,
    held: Modifiers,
    cursor: Option<Point>,
    nodes: impl FnOnce() -> Vec<Node>,
) -> Plan {
    let done = |events: Vec<Event>, pacing: Pacing| Plan {
        events,
        pacing,
        held,
        reply: Reply::ok(),
    };
    let answer = |reply: Reply| Plan {
        events: Vec::new(),
        pacing: Pacing::Batch,
        held,
        reply,
    };
    let at_once = Pacing::Pointer(Duration::ZERO);
    match interaction {
        Interaction::Move { to, over } if over.is_zero() => done(vec![moved(to)], at_once),
        Interaction::Move { to, over } => {
            let from = cursor.unwrap_or(to);
            let steps = u32::try_from(over.as_millis() / 16)
                .unwrap_or(u32::MAX)
                .max(1);
            done(
                path(from, to, steps).collect(),
                Pacing::Pointer(over / steps),
            )
        }
        Interaction::Down(button) => done(vec![pressed(button)], at_once),
        Interaction::Up(button) => done(vec![released(button)], at_once),
        Interaction::Click(at, button, modifiers) => {
            done(click(at, button, modifiers, held), at_once)
        }
        Interaction::DoubleClick(at) => done(
            vec![
                moved(at),
                pressed(mouse::Button::Left),
                released(mouse::Button::Left),
                pressed(mouse::Button::Left),
                released(mouse::Button::Left),
            ],
            at_once,
        ),
        Interaction::Drag {
            from,
            to,
            steps,
            over,
        } => {
            let events = [moved(from), pressed(mouse::Button::Left)]
                .into_iter()
                .chain(path(from, to, steps))
                .chain([released(mouse::Button::Left)])
                .collect();
            done(events, Pacing::Pointer(over / steps))
        }
        Interaction::Scroll { at, dx, dy } => done(
            vec![
                moved(at),
                Event::Mouse(mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Lines { x: dx, y: dy },
                }),
            ],
            at_once,
        ),
        Interaction::Key(keystroke) => done(key_events(&keystroke, held).into(), Pacing::Batch),
        Interaction::KeyDown(keystroke) => {
            let held = held | keystroke.modifiers;
            Plan {
                events: key_down_events(&keystroke, held).into(),
                pacing: Pacing::Batch,
                held,
                reply: Reply::ok(),
            }
        }
        Interaction::KeyUp(keystroke) => {
            let held = held - keystroke.modifiers;
            Plan {
                events: key_up_events(&keystroke, held).into(),
                pacing: Pacing::Batch,
                held,
                reply: Reply::ok(),
            }
        }
        Interaction::Type { keystrokes, any } => {
            if !any && let Err(e) = target::typing_focus(&nodes()) {
                return answer(Reply::err(e));
            }
            let events = keystrokes
                .iter()
                .flat_map(|k| key_events(k, held))
                .collect();
            done(events, Pacing::Batch)
        }
        Interaction::Drop(path) => done(
            vec![
                Event::Window(window::Event::FileHovered(path.clone())),
                Event::Window(window::Event::FileDropped(path)),
            ],
            Pacing::Batch,
        ),
        Interaction::Tap { target, nth } => match target::pick(&nodes(), &target, nth) {
            Ok(node) => {
                let (x, y) = target::centre(node.rect());
                Plan {
                    reply: Reply::ok_with(format!("{x} {y}")),
                    ..done(
                        click(
                            Point::new(x, y),
                            mouse::Button::Left,
                            Modifiers::empty(),
                            held,
                        ),
                        at_once,
                    )
                }
            }
            Err(e) => answer(Reply::err(e)),
        },
        Interaction::Hover { target, nth } => match target::pick(&nodes(), &target, nth) {
            Ok(node) => {
                let (x, y) = target::centre(node.rect());
                Plan {
                    reply: Reply::ok_with(format!("{x} {y}")),
                    ..done(vec![moved(Point::new(x, y))], at_once)
                }
            }
            Err(e) => answer(Reply::err(e)),
        },
        Interaction::Find { target, nth } => answer(match target::pick(&nodes(), &target, nth) {
            Ok(node) => Reply::ok_with(target::rect_words(node.rect())),
            Err(e) => Reply::err(e),
        }),
        Interaction::FindAll(target) => {
            let nodes = nodes();
            let lines: Vec<String> = nodes
                .iter()
                .filter(|n| target.matches(n))
                .map(|n| {
                    let words = target::rect_words(n.rect());
                    if n.visible.is_some() {
                        words
                    } else {
                        format!("{words} hidden")
                    }
                })
                .collect();
            answer(if lines.is_empty() {
                Reply::err(target::not_found(&nodes, &target))
            } else {
                Reply::list(lines)
            })
        }
        Interaction::Tree { all } => {
            let nodes = nodes();
            let lines = target::shown(&nodes, all)
                .into_iter()
                .map(|(i, node)| target::node_line(i, node))
                .collect();
            answer(Reply::list(lines))
        }
    }
}

/// Move, press, release; with `modifiers`, held around the click on top of
/// the ones `keydown` holds.
fn click(at: Point, button: mouse::Button, modifiers: Modifiers, held: Modifiers) -> Vec<Event> {
    let mut events = vec![moved(at), pressed(button), released(button)];
    if !modifiers.is_empty() {
        events.insert(
            0,
            Event::Keyboard(iced::keyboard::Event::ModifiersChanged(modifiers | held)),
        );
        events.push(Event::Keyboard(iced::keyboard::Event::ModifiersChanged(
            held,
        )));
    }
    events
}

fn moved(position: Point) -> Event {
    Event::Mouse(mouse::Event::CursorMoved { position })
}

fn pressed(button: mouse::Button) -> Event {
    Event::Mouse(mouse::Event::ButtonPressed(button))
}

fn released(button: mouse::Button) -> Event {
    Event::Mouse(mouse::Event::ButtonReleased(button))
}

/// `steps` evenly spaced moves from `from` (exclusive) to `to` (inclusive).
fn path(from: Point, to: Point, steps: u32) -> impl Iterator<Item = Event> {
    (1..=steps).map(move |i| {
        let t = i as f32 / steps as f32;
        moved(Point::new(
            from.x + (to.x - from.x) * t,
            from.y + (to.y - from.y) * t,
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Keystroke;
    use crate::target::{Kind, Target, node};

    fn save() -> Node {
        node(Kind::Text, None, (0.0, 0.0, 40.0, 20.0), Some("Save"))
    }

    fn none() -> Vec<Node> {
        Vec::new()
    }

    fn tap(target: &str) -> Interaction {
        Interaction::Tap {
            target: Target::parse(target),
            nth: None,
        }
    }

    #[test]
    fn tap_clicks_the_centre_of_the_match() {
        let plan = plan(tap("Save"), Modifiers::empty(), None, || vec![save()]);
        assert_eq!(
            plan.events,
            [
                moved(Point::new(20.0, 10.0)),
                pressed(mouse::Button::Left),
                released(mouse::Button::Left)
            ]
        );
        assert_eq!(plan.pacing, Pacing::Pointer(Duration::ZERO));
        assert_eq!(plan.reply.text(), "ok 20 10");
    }

    #[test]
    fn an_ambiguous_tap_delivers_nothing() {
        let plan = plan(tap("Save"), Modifiers::empty(), None, || {
            vec![save(), save()]
        });
        assert!(plan.events.is_empty());
        assert!(
            plan.reply.text().starts_with("err ambiguous: 2 matches"),
            "{}",
            plan.reply.text()
        );
    }

    #[test]
    fn click_modifiers_wrap_the_click_over_held_ones() {
        let click = Interaction::Click(Point::ORIGIN, mouse::Button::Left, Modifiers::CTRL);
        let plan = plan(click, Modifiers::SHIFT, None, none);
        assert_eq!(plan.events.len(), 5);
        assert_eq!(
            plan.events.first(),
            Some(&Event::Keyboard(iced::keyboard::Event::ModifiersChanged(
                Modifiers::CTRL | Modifiers::SHIFT
            )))
        );
        assert_eq!(
            plan.events.last(),
            Some(&Event::Keyboard(iced::keyboard::Event::ModifiersChanged(
                Modifiers::SHIFT
            )))
        );
        assert_eq!(plan.held, Modifiers::SHIFT);
    }

    #[test]
    fn a_slow_move_starts_at_the_cursor() {
        let to = Point::new(60.0, 0.0);
        let slow = Interaction::Move {
            to,
            over: Duration::from_millis(100),
        };
        let from_cursor = plan(slow.clone(), Modifiers::empty(), Some(Point::ORIGIN), none);
        assert_eq!(from_cursor.events.len(), 6);
        assert_eq!(from_cursor.events.last(), Some(&moved(to)));
        assert_ne!(from_cursor.events.first(), Some(&moved(to)));
        assert_eq!(
            from_cursor.pacing,
            Pacing::Pointer(Duration::from_millis(100) / 6)
        );
        let no_cursor = plan(slow, Modifiers::empty(), None, none);
        assert!(no_cursor.events.iter().all(|e| *e == moved(to)));
    }

    #[test]
    fn keydown_holds_and_keyup_releases_modifiers() {
        let key = Keystroke::parse("ctrl+a").unwrap();
        let down = plan(
            Interaction::KeyDown(key.clone()),
            Modifiers::empty(),
            None,
            none,
        );
        assert!(down.held.contains(Modifiers::CTRL));
        let up = plan(Interaction::KeyUp(key), down.held, None, none);
        assert!(up.held.is_empty());
    }

    #[test]
    fn typing_needs_a_focused_text_field_unless_any() {
        let keystrokes = vec![
            Keystroke::character('h', Modifiers::empty()),
            Keystroke::character('i', Modifiers::empty()),
        ];
        let refused = plan(
            Interaction::Type {
                keystrokes: keystrokes.clone(),
                any: false,
            },
            Modifiers::empty(),
            None,
            none,
        );
        assert!(refused.events.is_empty());
        assert!(refused.reply.text().contains("no text field has the focus"));
        let any = plan(
            Interaction::Type {
                keystrokes,
                any: true,
            },
            Modifiers::empty(),
            None,
            || panic!("--any reads no inventory"),
        );
        assert_eq!(any.events.len(), 8);
        assert_eq!(any.pacing, Pacing::Batch);
        assert_eq!(any.reply, Reply::ok());
    }

    #[test]
    fn find_all_marks_hidden_matches() {
        let mut hidden = node(Kind::Text, None, (0.0, 30.0, 40.0, 20.0), Some("Save"));
        hidden.visible = None;
        let found = plan(
            Interaction::FindAll(Target::parse("Save")),
            Modifiers::empty(),
            None,
            || vec![save(), hidden],
        );
        let text = found.reply.text();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "ok 2");
        assert!(lines[2].ends_with(" hidden"), "{text}");
        let missing = plan(
            Interaction::FindAll(Target::parse("Open")),
            Modifiers::empty(),
            None,
            none,
        );
        assert!(missing.reply.text().starts_with("err not found: "));
    }
}
