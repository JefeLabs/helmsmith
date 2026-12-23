use super::*;

#[test]
fn only_a_data_name_is_a_placeholder() {
    assert_eq!(
        data_placeholder("Plan from {data.my_tickets}"),
        Some("my_tickets")
    );
    assert_eq!(data_placeholder("{data.a} and {data.b}"), Some("a"));
    for text in [
        "fmt.Println(\"{name}\")",
        "{\"a\": 1}",
        "{data.MyTickets}",
        "{data.1st}",
        "{data.}",
        "{data.open",
        "{data.x-y}",
        "at {now}, since {last_run}",
    ] {
        assert_eq!(data_placeholder(text), None, "{text}");
    }
    let long = format!("{{data.{}}}", "a".repeat(41));
    assert_eq!(data_placeholder(&long), None);
    let longest = format!("{{data.{}}}", "a".repeat(40));
    assert!(data_placeholder(&longest).is_some());
}
