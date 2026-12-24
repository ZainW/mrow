use rune::Tx;

use super::{Jump, Tab, go_untracked, history, is_open, land, scroll_key};
use crate::app::App;
use crate::data::models::MergeRequest;
use crate::data::store::{Loadable, Store};

#[derive(Clone, Debug)]
pub struct Pending {
    request: String,
    place: Place,
}

#[derive(Clone, Debug)]
enum Place {
    Thread(Option<String>),
    Pipeline(Option<String>),
}

impl Place {
    fn tab(&self) -> Tab {
        match self {
            Self::Thread(_) => Tab::Conversation,
            Self::Pipeline(_) => Tab::Overview,
        }
    }
}

fn jump(s: &mut App, tx: &mut Tx, place: Place) {
    let Some(request) = s.store.selected_id.clone() else { return };
    history::remember(s);
    go_untracked(s, tx, Jump::Tab(place.tab()));
    history::let_go(s, &request, place.tab());
    s.detail_destination = Some(Pending { request, place });
    settle(s, tx);
}

pub fn thread(s: &mut App, tx: &mut Tx, id: Option<String>) {
    jump(s, tx, Place::Thread(id));
}

pub fn pipeline(s: &mut App, tx: &mut Tx, failed: Option<String>) {
    jump(s, tx, Place::Pipeline(failed));
}

pub(super) fn jobs_loading(s: &App, item: &MergeRequest) -> bool {
    matches!(s.store.jobs.get(&item.id), None | Some(Loadable::Idle | Loadable::Loading)) && !s.store.offline && item.pipeline.is_some()
}

pub fn settle(s: &mut App, tx: &mut Tx) -> bool {
    let Some(Pending { request, place }) = s.detail_destination.take() else { return false };
    let Some(item) = s.store.selected().filter(|m| m.id == request && s.tab(&m.id) == place.tab()).cloned() else { return false };
    match &place {
        Place::Thread(id) => match s.store.discussions.get(&request) {
            Some(Loadable::Loaded(threads)) => {
                let target = id.as_ref().and_then(|id| threads.iter().find(|t| &t.id == id));
                let open = target.or_else(|| threads.iter().find(|t| is_open(t))).or_else(|| threads.iter().find(|t| s.store.has_fresh(&item, t)));
                if let Some(thread) = open {
                    go_untracked(s, tx, Jump::Thread(thread.id.clone()));
                } else {
                    tx.scroll_to_instant(scroll_key(&request, Tab::Conversation), 0.0, 0.0);
                }
                true
            }
            Some(Loadable::Failed(_)) => true,
            _ if s.store.offline => true,
            _ => {
                s.detail_destination = Some(Pending { request, place });
                false
            }
        },
        Place::Pipeline(name) => {
            let jobs = s.store.jobs.get(&request);
            if jobs_loading(s, &item) {
                s.detail_destination = Some(Pending { request, place });
                return false;
            }
            tx.instant();
            land(tx, Tab::Overview, "pipeline".into(), 0.0);
            let failed = jobs.and_then(Loadable::value).and_then(|jobs| {
                name.as_ref()
                    .and_then(|name| jobs.iter().find(|job| &job.name == name && job.failed_hard()))
                    .or_else(|| jobs.iter().find(|job| job.failed_hard()))
            });
            if let Some(job) = failed.cloned() {
                if job.has_log && !s.store.open_logs.contains(&Store::log_key(&request, job.id)) {
                    s.store.toggle_log(&item, &job);
                }
                tx.scroll_key_to(format!("{}/pipeline/stage-{}/job-{}", Tab::Overview.list_key(), job.stage, job.id), 16.0);
            }
            true
        }
    }
}
