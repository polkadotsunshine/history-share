//! Resolved post-time decisions (state, schedule, tags) + the JSON/text
//! emitters that read off them.

use crate::cli::args::Args;
use crate::cli::json;
use crate::cli::output::Output;
use crate::config::{Config, PostState};

/// Resolved `state` + optional `publish_on` + merged `tags`. Precedence:
/// `--publish-on` -> `--post-state` -> `cfg.post_state` -> `Draft`.
/// Tags are `cfg.tags` followed by `--tag` flags, in that order.
pub(super) struct PostPlan<'a> {
    pub(super) state: PostState,
    pub(super) publish_on: Option<&'a str>,
    pub(super) tags: Vec<String>,
}

impl<'a> PostPlan<'a> {
    pub(super) fn resolve(args: &'a Args, cfg: &Config) -> Self {
        let publish_on = args.publish_on.as_deref();
        let state = if publish_on.is_some() {
            PostState::Queue
        } else {
            args.post_state.unwrap_or(cfg.post_state)
        };
        let tags = cfg
            .tags
            .iter()
            .chain(args.extra_tags.iter())
            .cloned()
            .collect();
        Self {
            state,
            publish_on,
            tags,
        }
    }

    /// Present-tense verb for the user-facing "doing X to N items..." message.
    pub(super) fn action_verb(&self) -> &'static str {
        match (self.state, self.publish_on.is_some()) {
            (_, true) => "scheduling",
            (PostState::Draft, _) => "drafting",
            (PostState::Queue, _) => "queueing",
            (PostState::Published, _) => "posting",
        }
    }

    pub(super) fn done_verb(&self) -> &'static str {
        match (self.state, self.publish_on.is_some()) {
            (_, true) => "scheduled",
            (PostState::Draft, _) => "drafted",
            (PostState::Queue, _) => "queued",
            (PostState::Published, _) => "posted",
        }
    }
}

fn json_publish_on(publish_on: Option<&str>) -> String {
    match publish_on {
        Some(t) => json::string(t),
        None => "null".into(),
    }
}

pub(super) fn emit_dry_run(items: &[String], plan: &PostPlan<'_>, out: &Output) {
    if out.is_json() {
        out.data(format!(
            r#"{{"dry_run":true,"state":{},"publish_on":{},"items":{}}}"#,
            json::string(plan.state.as_tumblr_str()),
            json_publish_on(plan.publish_on),
            json::array(items),
        ));
    } else {
        let header = match plan.publish_on {
            Some(when) => format!(
                "would have scheduled {} item(s) for {}:",
                out.bold(items.len()),
                out.bold(when),
            ),
            None => format!(
                "would have {} {} item(s):",
                plan.done_verb(),
                out.bold(items.len()),
            ),
        };
        out.info(header);
        // Right-align numbers to match the interactive prompt.
        let width = items.len().to_string().len();
        for (i, s) in items.iter().enumerate() {
            out.data(format!("  {:>width$}. {s}", i + 1));
        }
    }
}

pub(super) fn emit_post_result(items: &[String], blog: &str, plan: &PostPlan<'_>, out: &Output) {
    if out.is_json() {
        out.data(format!(
            r#"{{"posted":{},"blog":{},"state":{},"publish_on":{},"items":{}}}"#,
            items.len(),
            json::string(blog),
            json::string(plan.state.as_tumblr_str()),
            json_publish_on(plan.publish_on),
            json::array(items)
        ));
    } else {
        let tail = match plan.publish_on {
            Some(when) => format!(" for {}", out.bold(when)),
            None => String::new(),
        };
        out.success(format!(
            "{} {} item(s) to {}{}",
            plan.done_verb(),
            out.bold(items.len()),
            out.bold(blog),
            tail,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::output::ColorMode;
    use crate::config::SinceWindow;

    fn args_with(post_state: Option<PostState>, publish_on: Option<&str>) -> Args {
        Args {
            mode: crate::cli::args::Mode::Share,
            config_path: std::path::PathBuf::new(),
            profile: None,
            dry_run: false,
            no_input: false,
            json: false,
            verbosity: 0,
            color: ColorMode::Never,
            since_window: SinceWindow::Within(86_400),
            post_state,
            publish_on: publish_on.map(String::from),
            batch: 15,
            extra_tags: Vec::new(),
        }
    }

    #[test]
    fn post_plan_publish_on_forces_queue() {
        let a = args_with(Some(PostState::Draft), Some("2026-06-01T12:00:00Z"));
        let cfg = Config {
            post_state: PostState::Published,
            ..Config::default()
        };
        let plan = PostPlan::resolve(&a, &cfg);
        assert_eq!(plan.state, PostState::Queue);
        assert_eq!(plan.publish_on, Some("2026-06-01T12:00:00Z"));
    }

    #[test]
    fn post_plan_args_overrides_config() {
        let a = args_with(Some(PostState::Draft), None);
        let cfg = Config {
            post_state: PostState::Published,
            ..Config::default()
        };
        let plan = PostPlan::resolve(&a, &cfg);
        assert_eq!(plan.state, PostState::Draft);
        assert!(plan.publish_on.is_none());
    }

    #[test]
    fn post_plan_falls_back_to_config() {
        let a = args_with(None, None);
        let cfg = Config {
            post_state: PostState::Queue,
            ..Config::default()
        };
        let plan = PostPlan::resolve(&a, &cfg);
        assert_eq!(plan.state, PostState::Queue);
    }

    #[test]
    fn post_plan_verbs_track_state_and_schedule() {
        let cfg = Config::default();

        let a = args_with(Some(PostState::Draft), None);
        let p = PostPlan::resolve(&a, &cfg);
        assert_eq!(p.action_verb(), "drafting");
        assert_eq!(p.done_verb(), "drafted");

        let a = args_with(Some(PostState::Queue), None);
        let p = PostPlan::resolve(&a, &cfg);
        assert_eq!(p.action_verb(), "queueing");
        assert_eq!(p.done_verb(), "queued");

        let a = args_with(Some(PostState::Published), None);
        let p = PostPlan::resolve(&a, &cfg);
        assert_eq!(p.action_verb(), "posting");
        assert_eq!(p.done_verb(), "posted");

        // publish_on flips both verbs regardless of underlying state.
        let a = args_with(Some(PostState::Draft), Some("2026-06-01T12:00:00Z"));
        let p = PostPlan::resolve(&a, &cfg);
        assert_eq!(p.action_verb(), "scheduling");
        assert_eq!(p.done_verb(), "scheduled");
    }
}
