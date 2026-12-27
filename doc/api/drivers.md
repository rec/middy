# drivers

Adapt an input queue or output sink to middy's live workflows. Implement
Receiver for incoming items, StreamReceiver when replies must match a
source and Sender for outgoing messages.

```rust
use middy::{
    drivers::{Receiver, Sender, StreamReceiver},
    events::{InputItem, Payload},
    midi,
    tuning::{self, BulkDumpRequest, Query},
};
use std::{collections::VecDeque, time::Duration};

struct Queue(VecDeque<InputItem>);
impl Receiver for Queue {
    fn receive(&mut self, _: Duration) -> midi::Result<Option<InputItem>> {
        Ok(self.0.pop_front())
    }

    fn check_monitor(&self) -> midi::Result<()> {
        Ok(())
    }
}
impl StreamReceiver for Queue {
    fn input_stream(&mut self) -> midi::Result<&str> {
        Ok("keyboard")
    }
}

#[derive(Default)]
struct Capture(Vec<Payload>);
impl Sender for Capture {
    fn send(&mut self, message: Payload) -> midi::Result<()> {
        self.0.push(message);
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = Queue(VecDeque::new());
    let mut output = Capture::default();
    let request = BulkDumpRequest::new(1, 2)?;
    let mut query = Query::new(request.into(), "keyboard".into(), 1_000_000)?;
    let report = tuning::query(&mut query, &mut input, &mut output, None)?;
    assert_eq!(report.status, "timed_out");
    assert_eq!(output.0.len(), 1);
    Ok(())
}
```
