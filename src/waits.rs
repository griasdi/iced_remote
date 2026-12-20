//! `wait-idle`, `wait-for` and `wait-gone`: which waits are answered at an
//! instant, and when the loop must look again.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use iced::Rectangle;
use iced::window;

use crate::reply::Reply;
use crate::target::{self, Node, Target};

/// How long only redraws may keep `wait-idle` busy before it answers
/// `ok animating`.
const ANIMATING_AFTER: Duration = Duration::from_secs(1);
/// How long a running task keeps `wait-idle` from answering `ok idle` or
/// `ok animating`; a task that runs longer, or never ends, stops counting.
const TASK_BUSY_MAX: Duration = Duration::from_secs(5);
/// How long after an update the interface still counts as redrawing: a
/// `window::frames()` loop answers each frame with a message, and between the
/// frame and that message no redraw is pending.
const UPDATE_GAP: Duration = Duration::from_millis(50);
/// How often `wait-for` and `wait-gone` look at the interface.
const TARGET_POLL: Duration = Duration::from_millis(50);

/// What the host did lately, as the idle waits read it.
pub(crate) struct Activity {
    /// When the last host event that was not a heartbeat arrived.
    pub(crate) last_activity: Instant,
    /// When `update` last ran, heartbeat or not.
    pub(crate) last_update: Instant,
    /// Some window's redraw is due now.
    pub(crate) redraw_due: bool,
    /// When the last task that counts as running stops counting (`busy_until`).
    pub(crate) busy_until: Option<Instant>,
}

/// A `wait-idle`.
pub(crate) struct IdleWait {
    pub(crate) quiet: Duration,
    /// How long past the quiet time the wait lasts.
    pub(crate) timeout: Duration,
    pub(crate) since: Instant,
}

/// A `wait-for` (`appear`) or `wait-gone`.
pub(crate) struct TargetWait {
    pub(crate) window: window::Id,
    pub(crate) target: Target,
    pub(crate) appear: bool,
    pub(crate) deadline: Instant,
}

/// The pending waits, each with the handle its reply goes to.
pub(crate) struct Waits<R> {
    idle: Vec<(IdleWait, R)>,
    targets: Vec<(TargetWait, R)>,
    /// When the target waits last looked at the interface.
    last_check: Instant,
}

impl<R> Waits<R> {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            idle: Vec::new(),
            targets: Vec::new(),
            last_check: now,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.idle.is_empty() && self.targets.is_empty()
    }

    pub(crate) fn idle(&mut self, wait: IdleWait, reply: R) {
        self.idle.push((wait, reply));
    }

    /// Answers at once when `nodes` already show the target (or its absence); keeps it otherwise.
    pub(crate) fn target(
        &mut self,
        wait: TargetWait,
        nodes: &[Node],
        now: Instant,
        reply: R,
    ) -> Option<(R, Reply)> {
        if let Some(answer) = target_state(nodes, &wait.target, wait.appear) {
            return Some((reply, answer));
        }
        self.last_check = now;
        self.targets.push((wait, reply));
        None
    }

    /// The windows (each once) whose inventory `answer` needs, `None` while no target poll is due.
    pub(crate) fn poll_windows(&self, now: Instant) -> Option<Vec<window::Id>> {
        if self.targets.is_empty() {
            return None;
        }
        let expired = self.targets.iter().any(|(w, _)| now >= w.deadline);
        if now < self.last_check + TARGET_POLL && !expired {
            return None;
        }
        let mut ids = Vec::new();
        for (wait, _) in &self.targets {
            if !ids.contains(&wait.window) {
                ids.push(wait.window);
            }
        }
        Some(ids)
    }

    /// Every wait answered at `now`; `inventories` are the open windows `poll_windows` named
    /// (`None` when no poll was due); a target wait whose window is missing hears it closed.
    ///
    /// An idle wait answers `ok idle` once nothing but heartbeats happened for the quiet
    /// time, no frame is pending and no task is running; `ok animating` when only redraws
    /// kept it busy for another second; `err timeout` once the timeout has passed on top
    /// of the quiet time, with real activity in between.
    pub(crate) fn answer(
        &mut self,
        now: Instant,
        activity: &Activity,
        inventories: Option<&[(window::Id, Vec<Node>)]>,
    ) -> Vec<(R, Reply)> {
        let mut answers = Vec::new();
        if !self.idle.is_empty() {
            let redraw = activity.redraw_due || now < activity.last_update + UPDATE_GAP;
            let busy = activity.busy_until.is_some();
            for (wait, reply) in std::mem::take(&mut self.idle) {
                let quiet_at = activity.last_activity.max(wait.since) + wait.quiet;
                let answer = if now >= quiet_at && !redraw && !busy {
                    Reply::ok_with("idle")
                } else if now >= quiet_at + ANIMATING_AFTER && !busy {
                    Reply::ok_with("animating")
                } else if now >= wait.since + wait.quiet + wait.timeout {
                    Reply::err("timeout")
                } else {
                    self.idle.push((wait, reply));
                    continue;
                };
                answers.push((reply, answer));
            }
        }
        if let Some(inventories) = inventories {
            self.last_check = now;
            for (wait, reply) in std::mem::take(&mut self.targets) {
                let nodes = inventories
                    .iter()
                    .find(|(id, _)| *id == wait.window)
                    .map(|(_, nodes)| nodes);
                let answer = match nodes {
                    None => window_closed(wait.appear),
                    Some(nodes) => match target_state(nodes, &wait.target, wait.appear) {
                        Some(answer) => answer,
                        None if now >= wait.deadline => {
                            Reply::err(target::wait_timeout(nodes, &wait.target, wait.appear))
                        }
                        None => {
                            self.targets.push((wait, reply));
                            continue;
                        }
                    },
                };
                answers.push((reply, answer));
            }
        }
        answers
    }

    /// Answers the target waits on `window`, which has closed.
    pub(crate) fn window_closed(&mut self, window: window::Id) -> Vec<(R, Reply)> {
        let mut answers = Vec::new();
        for (wait, reply) in std::mem::take(&mut self.targets) {
            if wait.window == window {
                answers.push((reply, window_closed(wait.appear)));
            } else {
                self.targets.push((wait, reply));
            }
        }
        answers
    }

    /// The next instant a wait may be answered.
    pub(crate) fn next_deadline(&self, now: Instant, activity: &Activity) -> Option<Instant> {
        let idle = self.idle.iter().flat_map(|(wait, _)| {
            let quiet_at = activity.last_activity.max(wait.since) + wait.quiet;
            // Only instants still ahead: one that has passed and did not
            // answer the wait would make the loop spin.
            [
                quiet_at,
                activity.last_update + UPDATE_GAP,
                quiet_at + ANIMATING_AFTER,
                wait.since + wait.quiet + wait.timeout,
            ]
            .into_iter()
            .filter(move |at| *at > now)
        });
        let tasks = if self.idle.is_empty() {
            None
        } else {
            activity.busy_until
        };
        let check = (!self.targets.is_empty()).then_some(self.last_check + TARGET_POLL);
        let deadlines = self.targets.iter().map(|(wait, _)| wait.deadline);
        idle.chain(tasks).chain(check).chain(deadlines).min()
    }

    /// Every pending reply handle; the waits are dropped.
    pub(crate) fn drain(&mut self) -> Vec<R> {
        let idle = self.idle.drain(..).map(|(_, reply)| reply);
        let targets = self.targets.drain(..).map(|(_, reply)| reply);
        idle.chain(targets).collect()
    }
}

/// When the last task that counts as running stops counting, or `None` if
/// none does.
pub(crate) fn busy_until(tasks: &HashMap<u64, Instant>, now: Instant) -> Option<Instant> {
    tasks
        .values()
        .map(|&started| started + TASK_BUSY_MAX)
        .filter(|&until| until > now)
        .max()
}

/// What a target wait answers when its window closes: whatever it waited
/// to vanish is gone, whatever it waited for never comes.
fn window_closed(appear: bool) -> Reply {
    if appear {
        Reply::err("window closed")
    } else {
        Reply::ok()
    }
}

/// The reply a target wait gives now, or `None` while it keeps waiting.
fn target_state(nodes: &[Node], target: &Target, appear: bool) -> Option<Reply> {
    let first: Option<Rectangle> = nodes
        .iter()
        .filter(|n| target.matches(n))
        .find_map(|n| n.visible);
    match (appear, first) {
        (true, Some(visible)) => Some(Reply::ok_with(target::rect_words(visible))),
        (false, None) => Some(Reply::ok()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::{Kind, node};

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn quiet(t0: Instant) -> Activity {
        Activity {
            last_activity: t0 - Duration::from_secs(1),
            last_update: t0 - Duration::from_secs(1),
            redraw_due: false,
            busy_until: None,
        }
    }

    fn idle_wait(t0: Instant) -> IdleWait {
        IdleWait {
            quiet: ms(200),
            timeout: Duration::from_secs(10),
            since: t0,
        }
    }

    fn texts(answers: Vec<(u32, Reply)>) -> Vec<(u32, String)> {
        answers.into_iter().map(|(r, a)| (r, a.text())).collect()
    }

    fn save(visible: bool) -> Node {
        let mut save = node(Kind::Text, None, (0.0, 0.0, 40.0, 20.0), Some("Save"));
        if !visible {
            save.visible = None;
        }
        save
    }

    fn target_wait(
        window: window::Id,
        target: &str,
        appear: bool,
        deadline: Instant,
    ) -> TargetWait {
        TargetWait {
            window,
            target: Target::parse(target),
            appear,
            deadline,
        }
    }

    #[test]
    fn idle_answers_after_the_quiet_time() {
        let t0 = Instant::now();
        let mut waits = Waits::new(t0);
        waits.idle(idle_wait(t0), 1);
        assert!(waits.answer(t0 + ms(199), &quiet(t0), None).is_empty());
        assert_eq!(
            texts(waits.answer(t0 + ms(200), &quiet(t0), None)),
            [(1, "ok idle".to_owned())]
        );
        assert!(waits.is_empty());
    }

    #[test]
    fn redraws_turn_idle_into_animating_a_second_later() {
        let t0 = Instant::now();
        let activity = Activity {
            redraw_due: true,
            ..quiet(t0)
        };
        let mut waits = Waits::new(t0);
        waits.idle(idle_wait(t0), 1);
        assert!(waits.answer(t0 + ms(200), &activity, None).is_empty());
        assert_eq!(
            waits.next_deadline(t0 + ms(300), &activity),
            Some(t0 + ms(1200))
        );
        assert_eq!(
            texts(waits.answer(t0 + ms(1200), &activity, None)),
            [(1, "ok animating".to_owned())]
        );
    }

    #[test]
    fn a_busy_task_lets_idle_time_out() {
        let t0 = Instant::now();
        let activity = Activity {
            busy_until: Some(t0 + Duration::from_secs(60)),
            ..quiet(t0)
        };
        let mut waits = Waits::new(t0);
        waits.idle(idle_wait(t0), 1);
        for at in [200, 1200, 10_199] {
            assert!(
                waits.answer(t0 + ms(at), &activity, None).is_empty(),
                "{at}"
            );
        }
        assert_eq!(
            texts(waits.answer(t0 + ms(10_200), &activity, None)),
            [(1, "err timeout".to_owned())]
        );
    }

    #[test]
    fn a_visible_target_answers_at_once() {
        let t0 = Instant::now();
        let mut waits = Waits::new(t0);
        let id = window::Id::unique();
        let answer = waits.target(
            target_wait(id, "Save", true, t0 + ms(100)),
            &[save(true)],
            t0,
            1,
        );
        assert_eq!(
            answer.map(|(r, a)| (r, a.text())),
            Some((1, "ok 0 0 40 20".to_owned()))
        );
        assert!(waits.is_empty());
    }

    #[test]
    fn a_target_timeout_names_similar_texts() {
        let t0 = Instant::now();
        let mut waits = Waits::new(t0);
        let id = window::Id::unique();
        let nodes = vec![save(false)];
        assert!(
            waits
                .target(target_wait(id, "Sav", true, t0 + ms(10)), &nodes, t0, 1)
                .is_none()
        );
        let inventories = [(id, nodes)];
        assert_eq!(
            texts(waits.answer(t0 + ms(20), &quiet(t0), Some(&inventories))),
            [(1, "err timeout; similar: \"Save\"".to_owned())]
        );
    }

    #[test]
    fn a_missing_window_closes_target_waits() {
        let t0 = Instant::now();
        let mut waits = Waits::new(t0);
        let id = window::Id::unique();
        let deadline = t0 + Duration::from_secs(5);
        assert!(
            waits
                .target(target_wait(id, "Save", true, deadline), &[], t0, 1)
                .is_none()
        );
        assert!(
            waits
                .target(
                    target_wait(id, "Save", false, deadline),
                    &[save(true)],
                    t0,
                    2
                )
                .is_none()
        );
        assert_eq!(
            texts(waits.answer(t0 + ms(50), &quiet(t0), Some(&[]))),
            [(1, "err window closed".to_owned()), (2, "ok".to_owned())]
        );
    }

    #[test]
    fn targets_are_polled_every_50ms_or_at_a_deadline() {
        let t0 = Instant::now();
        let id = window::Id::unique();
        let mut waits = Waits::new(t0);
        waits.target(
            target_wait(id, "Save", true, t0 + Duration::from_secs(5)),
            &[],
            t0,
            1,
        );
        assert_eq!(waits.poll_windows(t0 + ms(10)), None);
        assert_eq!(waits.poll_windows(t0 + ms(50)), Some(vec![id]));

        let mut waits = Waits::new(t0);
        waits.target(target_wait(id, "Save", true, t0 + ms(10)), &[], t0, 1);
        assert_eq!(waits.poll_windows(t0 + ms(20)), Some(vec![id]));
    }

    #[test]
    fn young_tasks_keep_idle_busy_old_ones_do_not() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut tasks = HashMap::new();
        assert_eq!(busy_until(&tasks, t0), None);
        tasks.insert(1, t0);
        assert_eq!(busy_until(&tasks, at(1)), Some(at(5)));
        assert_eq!(busy_until(&tasks, at(6)), None);
        tasks.insert(2, at(3));
        assert_eq!(busy_until(&tasks, at(6)), Some(at(8)));
        assert_eq!(busy_until(&tasks, at(9)), None);
    }
}
