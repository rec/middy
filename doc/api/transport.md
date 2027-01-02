# transport

Open native MIDI clients and exchange raw packets. High-level Input and
Output handle decoding and playback. Use this layer for direct access
to a backend and its connection handles.

Each client owns a native thread through destruction. Native calls can
block indefinitely in process. Use new_subprocess for a shared worker
with deadlines. Return promptly from callbacks and never call transport
APIs from a callback. Byte packets can contain partial SysEx messages.
Use a bounded decoder to assemble them.

- `Result` Result of a transport operation with a native error category.
- `Error` Transport, worker or connection ownership failure.
- `Capability` The backend does not offer a requested feature.
- `Invalid` A supplied setting or packet is invalid.
- `Native` The operating system or native MIDI library reported an error.
- `Busy` Another operation owns the requested resource.
- `Closed` The connection is no longer available.
- `CallbackThread` This operation cannot run inside a native callback.
- `Worker` The isolated worker failed or lost communication.
- `Timeout` A worker operation exceeded its deadline.
- `Resource` A required native resource could not be allocated.
- `CompoundSend` A multi-message operation failed with partial progress.
- `completed_messages` Number of confirmed sends before failure, if known.
- `total_messages` Number of messages in the requested operation.
- `Midi1Bytes` Serial MIDI 1 byte stream.
- `Ump` Universal MIDI Packet words.
- `CoreMidi` macOS Core MIDI byte transport.
- `CoreMidiUmp` macOS Core MIDI packet transport.
- `AlsaSeq` Linux ALSA sequencer byte transport.
- `AlsaSeqUmp` Linux ALSA sequencer packet transport.
- `AlsaRaw` Linux ALSA raw MIDI device.
- `AlsaRawUmp` Linux ALSA raw UMP device.
- `WinMm` Windows multimedia MIDI transport.
- `WindowsMidiServices` Windows MIDI Services transport.
- `Absolute` Request timestamps on the backend's clock.
- `Off` Disable incoming timestamps.
- `InputOptions` Select a backend, timestamp mode and queue bounds for incoming packets.
- `OutputOptions` Select an encoding and optional backend for outgoing packets.
- `Packet` A native byte buffer or a Universal MIDI Packet.
- `Bytes` Bytes received together, possibly only part of a MIDI message.
- `Clock` Time source associated with a native input connection.
- `OutputConnection` Connected sender that owns its client until closure.
- `OutputConnection.send_byte_batch` Send an ordered batch of MIDI 1 byte packets in one worker request. The connection must use Midi1Bytes. Supply at least one packet, each containing 1 to i32::MAX bytes.

Success means the backend accepted every packet. A failure can occur
after it accepted some packets. For a CompoundSend error, completed_messages
gives the number of confirmed packets when known. None means progress
is uncertain. Retrying the whole batch can send some packets twice.
- `Input` A native input client for discovering and connecting raw packet sources.
- `Output` A native output client for discovering and connecting packet destinations.
- `Input.new` Create an in-process input client with the supplied transport options.
- `Output.new` Create an in-process output client with the supplied transport options.
- `args` Arguments passed to the subprocess worker.
- `program` Path to the worker executable.
- `mode` Timestamp mode used by this clock.
- `packet` Native packet data before decoding.
- `timestamp_ns` Arrival time in nanoseconds when enabled.
- `timestamps` Timestamp policy for received packets.
- `callback_panicked` Whether a callback terminated by panicking.
- `connect_typed` Connect to a selected port using a typed packet callback.
- `create_virtual_typed` Create a virtual endpoint with a typed packet callback.
- `diagnostics` Obtain a handle to inspect input loss and callback failures.
- `new_subprocess` Create a client whose native operations run in a separate worker process.
- `operation` Operation currently reported by the worker.
- `worker_diagnostics` Obtain a handle to the worker's health information.
- `worker_failure` Terminal error of the subprocess worker, when present.
- `close` Close the connection and return its client on success.

## Following input ports

- `all` Receive packets or decoded messages from a changing set of input ports with [Input::connect_all].
- `Input.connect_all` Follow matching input ports as they appear and disappear. Pass None for all ports, an empty list for none, or a list of exact names or case-sensitive wildcard patterns (only `*`). A port matching several patterns is opened once.

Supply a nonempty stream name and a positive SysEx byte limit. Each
source gets a stream name formed by appending a slash and its port
identity. Set `raw` to receive packets instead of decoded messages.
Both modes report diagnostics through [AllItem].

All sources share one callback. Return promptly so other ports can
deliver data. Never call transport operations from the callback.
Keep the [AllInputConnection] alive while receiving.

- `AllItem` One delivery from a port followed by [Input::connect_all]. Match the variant to get the message or packet and check for diagnostics in either mode.
- `AllItem.Decoded` A decoded MIDI message or a stream diagnostic.
- `AllItem.Raw` A received packet or a stream diagnostic, paired with the source's event clock.
- `AllInputConnection` Owns the connections to matching ports. Dropping this handle requests shutdown. Call [Self::close] to wait for shutdown and recover the input client.
- `AllInputConnection.diagnostics` Get a handle to inspect activity, packet loss and worker failures. You can keep it after closing the connection.
- `AllInputConnection.clock` Return the input client's transport clock. Individual ports have their own event clocks.
- `AllInputConnection.close` Stop following ports, drain accepted deliveries and wait for the worker to finish. Return the input client on success.
- `AllDiagnostics` Inspect the connection without consuming input. Clones share the same state and retain the final counts after shutdown.
- `AllDiagnostics.single_source` Return the stream name and event clock when exactly one port matches and is connected. Silent ports count.
- `AllDiagnostics.pending` Whether any decoder is waiting for the rest of a message. Always false in raw mode.
- `AllDiagnostics.last_packet_time` Local arrival time of the most recent packet across all ports, or None before the first packet.
- `AllDiagnostics.worker_failure` Return the terminal worker error, if any.
- `AllDiagnostics.dropped_packets` Total reported packet losses across current and disconnected ports.
