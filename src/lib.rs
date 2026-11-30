//! AMII (Anime Meme IDE Integration) for OpenIDEA.
//!
//! Thin host adapter delegating lifecycle, events, commands, and views to [`session::Session`].
//! Ported from `ani-memes/AMII` (Apache-2.0, Unthrottled) and `xirf/amii-vscode` (MIT).

mod assets;
mod emotion;
mod hooks;
mod session;
mod settings;
mod types;

use openidea_plugin::views::{Body, View, ViewEvent, Viewport, Views};
use openidea_plugin::{Context, Error, Event, Invocation, Plugin, register_plugin};

use crate::session::Session;

#[derive(Default)]
pub struct AmiiPlugin {
    session: Session,
}

impl Plugin for AmiiPlugin {
    fn activate(&mut self, _ctx: &Context) -> Result<(), Error> {
        self.session.activate()
    }

    fn handle_events(&mut self, events: &[Event], ctx: &Invocation) {
        self.session.handle_events(events, ctx);
    }

    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        self.session.run_command(id, ctx, arg)
    }
}

impl Views for AmiiPlugin {
    fn render(
        &mut self,
        _view: &str,
        _viewport: Option<Viewport>,
        _ctx: &Invocation,
    ) -> Result<View, Error> {
        Ok(View::new(Body::Message("AMII".into())))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        self.session.handle_view_event(view, event, ctx)
    }
}

register_plugin!(AmiiPlugin, views);
