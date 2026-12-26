//! Runs installs and updates one after another.

use crate::{AppAction, AppProgress, AppStep, Result};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use ts_rs::TS;

/// What the user asked for.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export)]
pub struct AppTask {
    pub id: String,
    pub name: String,
    pub action: AppAction,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct AppJob {
    pub id: String,
    pub name: String,
    pub action: AppAction,
    pub state: JobState,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", tag = "kind")]
#[ts(export)]
pub enum JobState {
    Waiting,
    Running(AppProgress),
    Done { restart: bool },
    Failed { message: String },
    Stopped,
}

#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AppQueue {
    pub jobs: Vec<AppJob>,
    pub running: bool,
    /// Why there is no restore point, if one was wanted.
    pub restore_point_error: Option<String>,
    #[serde(skip)]
    #[ts(skip)]
    stop_current: bool,
}

impl AppJob {
    fn is_open(&self) -> bool {
        matches!(self.state, JobState::Waiting | JobState::Running(_))
    }
}

#[derive(Clone, Default)]
pub struct Queue(Arc<Mutex<AppQueue>>);

impl Queue {
    fn lock(&self) -> MutexGuard<'_, AppQueue> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn state(&self) -> AppQueue {
        self.lock().clone()
    }

    pub fn is_running(&self) -> bool {
        self.lock().running
    }

    /// Adds tasks. Returns true if nothing was running, so that the caller starts `work`.
    pub fn add(&self, tasks: Vec<AppTask>) -> bool {
        let mut queue = self.lock();
        if !queue.running {
            *queue = AppQueue::default();
        }
        for AppTask { id, name, action } in tasks {
            if queue.jobs.iter().any(|j| j.id == id && j.is_open()) {
                continue;
            }
            // A second try replaces the result of the first.
            queue.jobs.retain(|j| j.id != id);
            queue.jobs.push(AppJob {
                id,
                name,
                action,
                state: JobState::Waiting,
            });
        }
        let must_start = !queue.running && !queue.jobs.is_empty();
        queue.running |= must_start;
        must_start
    }

    /// Drops what is waiting and cancels a download. An installer that already runs is
    /// left alone, because stopping it halfway could break the app.
    pub fn stop(&self) {
        let mut queue = self.lock();
        queue.stop_current = true;
        for job in &mut queue.jobs {
            if job.state == JobState::Waiting {
                job.state = JobState::Stopped;
            }
        }
    }

    pub fn no_restore_point(&self, reason: String) {
        self.lock().restore_point_error = Some(reason);
    }

    /// Works through the queue until it is empty.
    pub fn work(
        &self,
        run: impl Fn(&AppJob, Progress) -> Result<bool>,
        changed: impl Fn() + Clone + Send + 'static,
    ) {
        while let Some(job) = self.next() {
            changed();
            let progress = Progress {
                queue: self.clone(),
                id: job.id.clone(),
                changed: Arc::new(Mutex::new(changed.clone())),
            };
            let state = match run(&job, progress) {
                Ok(restart) => JobState::Done { restart },
                Err(e) if e.code == "cancelled" => JobState::Stopped,
                Err(e) => JobState::Failed { message: e.message },
            };
            self.set(&job.id, state);
        }
        changed();
    }

    fn next(&self) -> Option<AppJob> {
        let mut queue = self.lock();
        queue.stop_current = false;
        let waiting = queue.jobs.iter_mut().find(|j| j.state == JobState::Waiting);
        let next = waiting.map(|job| {
            job.state = JobState::Running(AppProgress {
                step: AppStep::Waiting,
                percent: 0,
            });
            job.clone()
        });
        // Decided under the same lock as `add`, so that no task is left behind.
        queue.running = next.is_some();
        next
    }

    /// Changes a running job. Returns whether anything is different now.
    fn set(&self, id: &str, state: JobState) -> bool {
        let mut queue = self.lock();
        let job = queue.jobs.iter_mut().find(|j| j.id == id);
        match job {
            Some(job) if matches!(job.state, JobState::Running(_)) && job.state != state => {
                job.state = state;
                true
            }
            _ => false,
        }
    }
}

/// Link between a running job and the queue.
#[derive(Clone)]
pub struct Progress {
    queue: Queue,
    id: String,
    changed: Arc<Mutex<dyn Fn() + Send>>,
}

impl Progress {
    pub fn report(&self, progress: AppProgress) {
        if self.queue.set(&self.id, JobState::Running(progress)) {
            (self.changed.lock().unwrap_or_else(PoisonError::into_inner))();
        }
    }

    pub fn should_stop(&self) -> bool {
        let queue = self.queue.lock();
        let is_installing = queue.jobs.iter().any(|j| {
            j.id == self.id
                && matches!(j.state, JobState::Running(p) if p.step == AppStep::Installing)
        });
        queue.stop_current && !is_installing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wcc_core::ApiError;

    fn task(id: &str) -> AppTask {
        AppTask {
            id: id.into(),
            name: id.into(),
            action: AppAction::Update,
        }
    }

    fn at(step: AppStep) -> AppProgress {
        AppProgress { step, percent: 10 }
    }

    fn states(queue: &Queue) -> Vec<JobState> {
        queue.state().jobs.into_iter().map(|j| j.state).collect()
    }

    #[test]
    fn one_failure_does_not_stop_the_others() {
        let queue = Queue::default();
        assert!(queue.add(vec![task("a"), task("b"), task("a")]));
        assert!(!queue.add(vec![task("b"), task("c")]));
        queue.work(
            |job, _| match job.id.as_str() {
                "a" => Err(ApiError::new("winget", "broken")),
                id => Ok(id == "c"),
            },
            || {},
        );
        let message = "broken".to_owned();
        assert_eq!(
            states(&queue),
            [
                JobState::Failed { message },
                JobState::Done { restart: false },
                JobState::Done { restart: true },
            ]
        );
        assert!(!queue.is_running());
        // The next round starts with an empty list.
        assert!(queue.add(vec![task("a")]));
        assert_eq!(states(&queue), [JobState::Waiting]);
    }

    #[test]
    fn stopping_cancels_a_download_but_not_an_installer() {
        for (step, expected) in [
            (AppStep::Downloading, JobState::Stopped),
            (AppStep::Installing, JobState::Done { restart: false }),
        ] {
            let queue = Queue::default();
            queue.add(vec![task("a"), task("b")]);
            let same = queue.clone();
            queue.work(
                move |_, progress| {
                    progress.report(at(step));
                    same.stop();
                    match progress.should_stop() {
                        true => Err(ApiError::new("cancelled", "")),
                        false => Ok(false),
                    }
                },
                || {},
            );
            assert_eq!(states(&queue), [expected, JobState::Stopped]);
        }
    }

    #[test]
    fn a_task_added_after_a_stop_still_runs() {
        let queue = Queue::default();
        queue.add(vec![task("a")]);
        let same = queue.clone();
        queue.work(
            move |job, progress| {
                if job.id == "a" {
                    same.stop();
                    same.add(vec![task("b")]);
                }
                match progress.should_stop() {
                    true => Err(ApiError::new("cancelled", "")),
                    false => Ok(false),
                }
            },
            || {},
        );
        let done = JobState::Done { restart: false };
        assert_eq!(states(&queue), [JobState::Stopped, done]);
    }

    #[test]
    fn late_progress_does_not_reopen_a_job() {
        let queue = Queue::default();
        queue.add(vec![task("a")]);
        let kept = Arc::new(Mutex::new(None));
        let keep = kept.clone();
        queue.work(
            move |_, progress| {
                *keep.lock().unwrap() = Some(progress);
                Ok(false)
            },
            || {},
        );
        let progress = kept.lock().unwrap().take().unwrap();
        progress.report(at(AppStep::Downloading));
        assert_eq!(states(&queue), [JobState::Done { restart: false }]);
    }
}
