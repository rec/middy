# ci

Discover MIDI-CI peers and exchange management messages. A MUID identifies
one participant during a session. This module covers discovery and
endpoint management in MIDI-CI 1.2.1. Profiles and Property Exchange
are outside its scope.

## browse

Run a fresh browser. The caller owns the connections and serializes
access. An ungrouped route uses MIDI 1 bytes. A route with an explicit
group uses UMP SysEx7. The report counts complete action handoffs and
identifies a partial or interrupted send as uncertain. Cancelling between
packets sets uncertain_token for that action. Cancelling before its first
packet leaves it unset.

The browser stops if an incoming SysEx payload exceeds its size limit
or UMP assembly exceeds its byte budget. These limits apply to reception.
Outbound requests are independent of them. The session's reply_byte_limit
controls how many bytes of provisional replies it retains.

<!-- python -->
Pass a new Browser, its input and the output for the route. Use a
dedicated receiver so another consumer cannot take a discovery reply.

Returns

    A BrowseReport. Check status and uncertain_token before deciding
    whether to start another discovery.

See also

    Browser, Session, Route

## Management messages

- `Address` Select one channel, a group or the entire function block.
- `Header` Source and destination MUIDs, protocol version and address shared by MIDI-CI messages.
- `Identity` Manufacturer, family, model and revision used for discovery.
- `DiscoveryInfo` Identity and communication limits advertised by a participant.
- `Notice` Details of a positive or negative acknowledgment.
- `Discovery` Announce the sender and request replies from peers.
- `DiscoveryReply` Advertise the responding participant's identity and capabilities.
- `EndpointInquiry` Request information about a particular endpoint.
- `EndpointReply` Supply the requested endpoint information.
- `InvalidateMuid` Notify participants that a MUID must be retired.
- `Ack` Acknowledge a MIDI-CI message.
- `Nak` Report that a MIDI-CI message could not be handled.
- `decode` Return no result for non-CI data and unsupported families or selectors. Malformed supported messages fail. Keep the original SysEx for recovery.
- `channel` Construct an address for one MIDI channel from 1 to 16.
- `channel_number` Selected channel, absent for group and function block addresses.
- `source_muid` Identifier of the participant sending this message.
- `destination_muid` Identifier of the recipient or the broadcast address.
- `version` MIDI-CI message format version.
- `address` Channel, group or function block addressed by the message.
- `family` Manufacturer's device family number.
- `model` Model number within the family.
- `identity` Device identification supplied during discovery.
- `capabilities` Advertised MIDI-CI capability bits.
- `max_sysex` Maximum SysEx size the participant advertises, in bytes.
- `output_path` Output path identifier supplied by the sender, if present.
- `header` Common MIDI-CI addressing information.
- `info` Identity and capabilities from discovery.
- `extensions` Additional bytes retained from the management message.
- `function_block` Function block identified by the reply, if supplied.
- `product_instance_id` Product instance identifier reported by the endpoint.
- `target` MUID to invalidate.
- `notice` Acknowledgment details, when present.
- `original` Message type being acknowledged.
- `status` Status code describing the acknowledgment.
- `status_data` Additional data associated with the status code.
- `details` Five detail bytes accompanying the status.
- `message_text` Raw seven-bit message text, including uninterpreted escapes.

## Sessions and browsing

- `Route` Pair an input stream and output destination with an optional UMP group.
- `Peer` Information learned about one remote MIDI-CI participant.
- `Action` Outgoing message with a token for reporting the send result.
- `Observation` Session event associated with a peer, message or pending action.
- `Session` Drive MIDI-CI management explicitly by feeding input, polling deadlines and reporting sends.
- `Browser` Coordinate discovery and endpoint inquiries over one route.

Drive discovery manually with start(), report_send(), feed() and poll(),
or let browse() handle the exchange on open connections.

```python
import middy as md

identity = md.ci.Identity(
    manufacturer=bytes([125, 0, 0]), family=1, model=1, revision=bytes(4)
)
browser = md.ci.Browser(
    local_muid=1, identity=identity,
    route=md.ci.Route(input='keys', output='synth')
)
assert len(browser.start(0)) == 1
```

- `BrowseReport` Peers found and progress of outgoing actions during a browse.
- `BrowseDiagnostic` Problem encountered during discovery or endpoint inquiry.
- `active` Whether this session can still participate in exchanges.
- `input` Stream used for replies on this route.
- `output` Destination used for requests on this route.
- `muid` Identifier assigned to the discovered participant.
- `route` Input and output path for the exchange.
- `token` Identifier correlating an outgoing action with its result.
- `message` Management message associated with this action or observation.
- `peer_muid` Identifier of the remote participant, when known.
- `local_muid` Identifier used by the local participant.
- `peers` Participants discovered so far.
- `pending_count` Number of outstanding requests.
- `discover` Prepare a discovery request and its response window.
- `inquire_endpoint` Prepare an inquiry for a known peer's endpoint.
- `report_send` Supply the outcome of handing an action to the output.
- `feed` Supply complete SysEx from the selected route and group at the given time. Assemble UMP SysEx7 before feeding the session.
- `poll` Process expired deadlines at the supplied time in nanoseconds.
- `reset` End outstanding exchanges and record the reason.
- `restart` Begin again with a fresh local MUID. Continue using the same monotonic clock, even after reset.
- `respond` Prepare a response to an incoming management request.
- `start` Begin browsing and return the first outgoing actions.
- `stop` End browsing with the supplied reason.
- `BrowseReport.status` Current or terminal state of the browse.
- `confirmed_actions` Actions handed off in full.
- `uncertain_token` Token of an action whose send outcome is unknown.
- `pending_tokens` Action tokens still awaiting confirmation.
- `diagnostics` Retained problems in observation order.
- `problems` Total problems, including those omitted from the diagnostic list.
- `kind` Category of the session event or diagnostic.

## browse_with

Run [browse] with a caller-supplied clock and a receiver that need not
implement `StreamReceiver`. Use a fresh browser and make sure the receiver
supplies the input named by the browser's route. This function cannot
check that connection before sending discovery. The clock must advance
during the scan for deadlines to expire.

Cancel before the first discovery packet to check that nothing was sent.

```rust
use middy::{ci, testing};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = testing::Input::new("in")?;
    let mut output = testing::Output::new();
    let route = ci::Route::new(input.stream().into(), "out".into(), None)?;
    let identity = ci::Identity::new(vec![125, 0, 0], 1, 2, vec![0; 4])?;
    let session = ci::Session::new(1, identity, route, 0, None, 1024, 2, 4, 4096)?;
    let mut browser = ci::Browser::new(session, 3_000_000_000, 100_000_000, 4_000_000_000, 16)?;
    let options = ci::Options::default();
    options.cancel.cancel();
    let mut clock = testing::ManualClock::new(0);
    let report = ci::browse_with(&mut browser, &mut input, &mut output, &mut clock, &options)?;
    assert_eq!(report.confirmed_actions, 0);
    assert_eq!(report.uncertain_token, None);
    Ok(())
}
```

## Rust API

- `BROADCAST_MUID` Destination identifier for all participants.
- `MAX_MUID` Largest permitted individual participant identifier.
- `GROUP` Address all channels in the group.
- `FUNCTION_BLOCK` Address the entire function block.
- `Header.new` Validate the source, destination, CI version and address.
- `Identity.new` Construct an identity from manufacturer and product codes.
- `DiscoveryInfo.new` Combine the device identity with its advertised capabilities and limits.
- `Notice.new` Validate acknowledgment details and optional explanatory text.
- `Body` Type-specific content of a management message.
- `Management` A validated CI header and body with extension bytes.
- `Management.new` Check that the header is valid for this body and retain the extension bytes.
- `body` Management operation and its associated data.
- `Management.kind` Numeric message subtype used for encoding.
- `sysex` Convert the management message to System Exclusive data.
- `Route.new` Bind named input and output paths to an optional UMP group.
- `Session.new` Start a local participant on the supplied route.
- `Update` An outgoing action or an observation produced by a session.
- `Send` An action waiting for the caller to send it.
- `Observe` Information for the caller that requires no transmission.
- `Browser.new` Set the local identity, route and discovery limits before starting.
- `Options.cancel` Optional cancellation request checked while browsing.
- `Options.payload_limit` Maximum incoming SysEx payload in bytes on MIDI 1 and UMP, excluding framing.
- `Options.byte_limit` Byte budget for incoming UMP SysEx7 assembly.

## Python arguments

- `argument.peer_limit` Maximum number of peers to track.
- `argument.exchange_limit` Maximum number of outstanding exchanges.
- `argument.reply_byte_limit` Maximum number of bytes of provisional replies to retain.
- `argument.browse.payload_limit` Maximum incoming SysEx payload in bytes on MIDI 1 and UMP, excluding framing.
- `argument.browse.byte_limit` Byte budget for incoming UMP SysEx7 assembly.
- `argument.sent` True if the outgoing action was handed off successfully.
- `argument.discovery_timeout` How long to collect discovery replies, in seconds or as a time expression.
- `argument.endpoint_timeout` How long to wait for each endpoint reply, in seconds or as a time expression.
- `argument.channel` Channel number from 1 to 16.
- `argument.DiscoveryReply.function_block` Function block identified by the reply, or None. Format version 2 accepts 0 to 31 and later versions accept 0 to 126. Version 1 omits the field.
