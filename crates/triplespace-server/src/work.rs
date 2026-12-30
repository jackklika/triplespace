//! The background work that reads the views or writes by them, run while they are whole
//! (03 §6.1; 0013 A133).
//!
//! A rebuild empties the views and makes them again, and until it has ended they can hold
//! less than the log: work done by them then would queue, compose, export or destroy the
//! wrong things. No unit of work opens meanwhile, but not all of the work opens one, and
//! what does would only fail again and again. So it is started and stopped as one: a server
//! that starts beside a rebuild, or beside what one that stopped left, waits with it, and a
//! server that is running when a rebuild begins stops it until the rebuild has ended. A
//! task stopped so is one whose process died, which each of them allows for (0104 §4).
//!
//! What works from `ops` alone (mail, purges, vacuuming) runs whatever state the views are
//! in, and so do the listeners.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use tokio::task::JoinSet;
use triplespace_api_action::App;

/// How often the views are asked after.
const EVERY: Duration = Duration::from_secs(1);

type Task = Pin<Box<dyn Future<Output = ()> + Send>>;

/// The tasks, each as what starts it.
#[derive(Default)]
pub struct Works(Vec<Box<dyn Fn() -> Task + Send>>);

impl Works {
    /// Adds a task, which `start` starts, again after each rebuild.
    pub fn add<F>(&mut self, start: impl Fn() -> F + Send + 'static)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.0.push(Box::new(move || Box::pin(start())));
    }

    /// [`Works::add`] for a task that is given the server.
    pub fn on<F>(&mut self, app: &App, start: impl Fn(App) -> F + Send + 'static)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let app = app.clone();
        self.add(move || start(app.clone()));
    }

    /// Runs the tasks whenever the views are whole, for as long as the server runs, and
    /// says once when they wait and once when they go on.
    pub async fn run_while_whole(self, app: App) {
        let mut running: Option<JoinSet<()>> = None;
        let mut waiting = false;
        loop {
            // Where the database does not answer, nothing is known: what runs goes on.
            match whole(&app).await {
                Ok(true) if running.is_none() => {
                    if waiting {
                        eprintln!("background work: the views are whole again; it runs");
                    }
                    waiting = false;
                    running = Some(self.0.iter().map(|start| start()).collect());
                }
                Ok(false) if !waiting => {
                    waiting = true;
                    // Dropping the set stops every task in it.
                    running = None;
                    eprintln!(
                        "background work: waits, and every request is answered 503: {}",
                        triplespace_projections::tenants::NOT_WHOLE
                    );
                }
                Ok(_) | Err(_) => {}
            }
            tokio::time::sleep(EVERY).await;
        }
    }
}

async fn whole(app: &App) -> Result<bool, String> {
    let client = app.pool().get().await.map_err(|e| e.to_string())?;
    triplespace_projections::tenants::whole(&**client)
        .await
        .map(|views| views.is_some())
        .map_err(|e| e.to_string())
}
