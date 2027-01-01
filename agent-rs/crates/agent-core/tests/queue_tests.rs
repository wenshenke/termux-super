//! Steering / follow-up queue tests: modes, removal, preview and clear.

mod common;

use agent_core::hooks::MessageQueues;
use agent_core::queue::{AgentQueues, QueueMode};
use agent_protocol::AgentMessage;

fn msg(text: &str) -> AgentMessage {
    AgentMessage::user_text(text)
}

#[test]
fn one_at_a_time_pop_consumes_only_the_oldest() {
    let q = AgentQueues::default();
    q.push_steering(msg("a"));
    q.push_steering(msg("b"));
    q.push_steering(msg("c"));

    let first = q.pop_steering();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].plain_text(), "a");
    assert_eq!(q.steering_len(), 2);

    let second = q.pop_steering();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].plain_text(), "b");
}

#[test]
fn all_mode_drains_the_whole_queue() {
    let q = AgentQueues::new(QueueMode::All, QueueMode::All);
    q.push_follow_up(msg("x"));
    q.push_follow_up(msg("y"));
    let drained = q.pop_follow_up();
    assert_eq!(drained.len(), 2);
    assert!(q.follow_up_len() == 0);
}

#[test]
fn remove_by_index_and_preview() {
    let q = AgentQueues::default();
    q.push_steering(msg("a"));
    q.push_steering(msg("b"));
    q.push_steering(msg("c"));

    let preview = q.preview_steering_text();
    assert_eq!(
        preview,
        vec!["a".to_string(), "b".to_string(), "c".to_string()]
    );

    let removed = q.remove_steering(1).expect("index 1 present");
    assert_eq!(removed.plain_text(), "b");
    assert_eq!(q.steering_len(), 2);
    assert!(q.remove_steering(5).is_none());
}

#[test]
fn follow_up_remove_and_clear() {
    let q = AgentQueues::default();
    q.push_follow_up(msg("one"));
    q.push_follow_up(msg("two"));
    assert_eq!(q.follow_up_len(), 2);
    q.remove_follow_up(0);
    assert_eq!(q.follow_up_len(), 1);
    q.clear();
    assert_eq!(q.steering_len(), 0);
    assert_eq!(q.follow_up_len(), 0);
}

#[test]
fn modes_are_configurable() {
    let q = AgentQueues::default();
    assert_eq!(q.steering_mode(), QueueMode::OneAtATime);
    q.set_steering_mode(QueueMode::All);
    assert_eq!(q.steering_mode(), QueueMode::All);
    q.set_follow_up_mode(QueueMode::OneAtATime);
    assert_eq!(q.follow_up_mode(), QueueMode::OneAtATime);
}
