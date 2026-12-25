//! The agent's character in the running game (the runtime's `POST
//! /visitor`): it stands where the user pointed for its task, looking as its
//! activity does, until the change is kept or reverted.

use crate::activity::Stance;
use crate::session::{Display, Session, SessionStatus};
use crate::state::{placement, AppState, Command};
use crate::tasks::{Item, PointedAt, Task, TaskStatus};
use crate::transport::SessionCall;

/// Where it stands, and its mood as `POST /visitor` names it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Visit {
    pub position: [f32; 3],
    pub normal: Option<[f32; 3]>,
    pub mood: &'static str,
}

/// From a `PointedAt`, whose equality is total.
impl Eq for Visit {}

/// Tells the running game's visitor where to be, once per change.
pub(crate) fn refresh(state: &mut AppState, commands: &mut Vec<Command>) {
    let Some(Session {
        id,
        status: SessionStatus::Running { debug_url, .. },
        ..
    }) = &state.session
    else {
        return;
    };
    // A new session has none.
    let told = state.visitor.filter(|(session, _)| session == id).and_then(|(_, visit)| visit);
    let visit = visit(state);
    if visit != told {
        commands.push(Command::Call {
            id: *id,
            debug_url: debug_url.clone(),
            call: SessionCall::Visitor(visit),
        });
        state.visitor = Some((*id, visit));
    }
}

fn visit(state: &AppState) -> Option<Visit> {
    let project = state.active.as_deref()?;
    // Only a picture drawn on this computer has a visitor.
    match Display::new(placement(state, project).session_mode(), state.no_gpu)? {
        Display::Headless => return None,
        Display::Hidden | Display::Window => {}
    }
    // The task being worked on, else the newest still open.
    let (_, spot, mood) = state
        .tasks
        .iter()
        .filter(|t| t.project == project)
        .filter_map(|t| Some((t, spot(t)?, mood(t, state.activity.get(&t.id)?.stance)?)))
        .max_by_key(|(t, ..)| (t.run.is_some(), t.id))?;
    Some(Visit {
        position: spot.position,
        normal: spot.normal,
        mood,
    })
}

/// The first place in the 3D scene its latest message with one points at.
fn spot(task: &Task) -> Option<&PointedAt> {
    task.transcript.iter().rev().find_map(|item| match item {
        Item::User { points, .. } => points.iter().find(|p| p.layer.is_none()),
        _ => None,
    })
}

fn mood(task: &Task, stance: Stance) -> Option<&'static str> {
    match stance {
        Stance::Thinking => Some("curious"),
        Stance::Working => Some("focused"),
        Stance::Waiting if task.status == TaskStatus::ReadyForReview => Some("pleased"),
        Stance::Waiting => Some("waiting"),
        Stance::Failed => Some("stuck"),
        Stance::Done => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::with_session;
    use crate::tasks::Run;
    use crate::transport::Timeline;

    fn state(session: u64) -> AppState {
        let status = SessionStatus::Running {
            debug_url: "http://127.0.0.1:1".into(),
            surface: None,
            pointer: Default::default(),
            timeline: Box::<Timeline>::default(),
        };
        AppState {
            no_gpu: false,
            tasks: vec![],
            ..with_session(session, None, status)
        }
    }

    fn at(x: f32, layer: Option<u32>) -> PointedAt {
        PointedAt {
            position: [x, 0.0, 0.0],
            normal: Some([0.0, 1.0, 0.0]),
            frame: 1,
            layer,
            code: None,
        }
    }

    fn says(points: Vec<PointedAt>) -> Item {
        Item::User {
            text: "this".into(),
            spoken: None,
            points,
        }
    }

    /// A task of the active project, `running` or as `status` left it.
    fn add(state: &mut AppState, id: u64, running: bool, status: TaskStatus, transcript: Vec<Item>) {
        let task: Task = serde_json::from_value(serde_json::json!({
            "id": id, "project": state.active, "title": "t", "status": {"kind": "in_progress"},
            "harness": "claude", "model": null, "session_id": null, "run": null, "transcript": [],
        }))
        .unwrap();
        let run = running.then(Run::default);
        state.tasks.push(Task { run, status, transcript, ..task });
        state.activity = crate::activity::activities(&state.tasks, &Default::default(), None);
    }

    /// What a step tells the game, as (x, mood).
    fn told(state: &mut AppState) -> Vec<Option<(f32, &'static str)>> {
        let mut commands = vec![];
        refresh(state, &mut commands);
        commands
            .into_iter()
            .map(|c| match c {
                Command::Call { call: SessionCall::Visitor(v), .. } => v.map(|v| (v.position[0], v.mood)),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn it_stands_where_its_task_was_pointed_at_until_the_change_is_settled() {
        let mut s = state(1);
        assert_eq!(told(&mut s), [], "nobody to call");
        add(&mut s, 1, true, TaskStatus::InProgress, vec![says(vec![at(1.0, None)]), says(vec![])]);
        assert_eq!(told(&mut s), [Some((1.0, "curious"))], "a follow-up without a spot stays there");
        assert_eq!(told(&mut s), [], "told once");
        for (status, mood) in [
            (TaskStatus::WaitingOnYou, Some((1.0, "waiting"))),
            (TaskStatus::ReadyForReview, Some((1.0, "pleased"))),
            (TaskStatus::Failed { summary: None }, Some((1.0, "stuck"))),
            (TaskStatus::Kept, None),
        ] {
            let transcript = s.tasks.pop().unwrap().transcript;
            add(&mut s, 1, false, status, transcript);
            assert_eq!(told(&mut s), [mood]);
        }
    }

    #[test]
    fn a_running_task_comes_first_and_each_session_is_told() {
        let mut s = state(1);
        add(&mut s, 1, true, TaskStatus::InProgress, vec![says(vec![at(1.0, None)])]);
        add(&mut s, 2, false, TaskStatus::ReadyForReview, vec![says(vec![at(2.0, None)])]);
        assert_eq!(told(&mut s), [Some((1.0, "curious"))]);
        s.session = state(2).session;
        assert_eq!(told(&mut s), [Some((1.0, "curious"))]);
    }

    #[test]
    fn a_sprite_or_a_session_without_a_picture_has_no_place_for_it() {
        let mut s = state(1);
        add(&mut s, 1, true, TaskStatus::InProgress, vec![says(vec![at(1.0, Some(0))])]);
        assert_eq!(told(&mut s), []);
        add(&mut s, 2, true, TaskStatus::InProgress, vec![says(vec![at(2.0, None)])]);
        s.no_gpu = true;
        assert_eq!(told(&mut s), []);
    }
}
