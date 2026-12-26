# ump

Encode and decode Universal MIDI Packets as sequences of 32-bit words.
Use a Decoder for chunks that may split packets and an Assembler for
data carried by multiple packets.
Choose byte order explicitly when converting words for a transport or file.

## Packet types

- `Noop` Utility packet with no musical effect.
- `JrClock` Jitter reduction clock value sent by the transmitter.
- `JrTimestamp` Jitter reduction timestamp for subsequent traffic.
- `DeltaClockstampTicksPerQuarter` Set the number of delta clockstamp ticks per quarter note.
- `DeltaClockstamp` Advance the sequence by a count of delta clockstamp ticks.
- `SysEx7Packet` A complete seven-bit SysEx payload or one fragment of it.
- `SysEx8Packet` Eight-bit SysEx data addressed by group and stream identifier.
- `MixedDataSet` Preserve the fourteen bytes after the data set identifier. One packet implies no acknowledgment of the transfer.
- `FlexData` Flexible data packet carrying timing, musical metadata or text.
- `StreamMessage` Stream-level endpoint, configuration or clip message.
- `OpaquePacket` Uninterpreted words retained for an unknown packet.
- `ticks` Clock count in the units of this utility message.
- `format` Packet position within a complete or multipart message.
- `stream_id` SysEx8 stream identifier within the group.
- `aborted` Whether the sender terminated the SysEx8 transfer early.
- `header` Whether this packet begins a Mixed Data Set chunk.
- `mds_id` Identifier linking a Mixed Data Set header and its payload.
- `status_bank` Bank defining how to interpret the Flex Data status.
- `status` Message subtype within its packet family.
- `words` Original 32-bit words in packet order.

## Encoding and assembly

- `encode` Encode one message as a sequence of UMP words.
- `decode` Decode a complete packet from its words.
- `word_count` Determine packet length in words from the first word.
- `bytes_to_words` Interpret groups of four bytes using the selected byte order.
- `words_to_bytes` Serialize packet words using the selected byte order.
- `DecodeDiagnostic` Location and cause of a packet decoding error.
- `Decoder` Retain incomplete packets between successive chunks of words.
- `Decoder.feed` Decode the next words and return messages and diagnostics in order.
- `word_offset` Position of the problem in the input word stream.
- `DataKind` Family of the assembled payload, such as SysEx7 or SysEx8.
- `AssemblyDiagnostic` Cause of a failed or incomplete multipart transfer.
- `AssembledData` Payload and addressing information recovered from one or more packets.
- `Assembler` Reconstruct multipart payloads within configured stream and byte limits.
- `kind` Protocol family of the reconstructed data.
- `function_block` Function block associated with the assembled data, if present.
- `text` Decoded text for payloads carrying a string.
- `active_streams` Number of partial transfers awaiting more packets.
- `retained_bytes` Bytes currently buffered across partial transfers.
- `Capabilities` Protocol support and SysEx8 capacity of an endpoint.
- `midi1` Whether the endpoint supports MIDI 1.
- `midi2` Whether the endpoint supports MIDI 2.
- `sysex8_streams` Number of supported SysEx8 streams.
- `supports` Check declared capabilities. An absent answer means these declarations cannot establish support.

## Packet builders

- `packetize_sysex7` Split seven-bit data into ordered SysEx7 packets for one group. The default payload limit is 1 MiB.
- `packetize_sysex8` Split bytes into SysEx8 packets for a group and stream. The default payload limit is 1 MiB.
- `packetize_flex_text` Encode text as one or more Flex Data packets.
- `packetize_stream_text` Encode text as one or more stream packets.
- `tempo` Build a Flex Data tempo message from beats per minute.
- `time_signature` Build a Flex Data time signature message.
- `metronome` Specify metronome clicks and accents in a Flex Data message.
- `key_signature` Specify a key signature for a group in a Flex Data message.
- `endpoint_discovery` Request selected endpoint information using a version and filter.
- `endpoint_info` Advertise endpoint protocol and function block information.
- `device_identity` Build a stream notification carrying the device identity.
- `stream_configuration` Build a stream configuration message for a selected protocol.
- `function_block_discovery` Request information about a function block.
- `function_block_info` Describe a function block and the groups it covers.
- `start_of_clip` Mark the start of the clip sequence.
- `end_of_clip` Mark the end of the clip sequence.

## Rust API

- `UmpValue` A message with a UMP wire representation.
- `encode_words` Validate the message and return its encoded words.
- `PacketValue` A recognized packet value or preserved opaque packet.
- `create` Validate utility fields against the packet bit widths.
- `SysEx7` Seven-bit System Exclusive data.
- `SysEx8` Eight-bit System Exclusive data.
- `Stream` Endpoint or clip stream traffic.
- `Opaque` Original words of an uninterpreted packet.
- `DEFAULT_SYSEX_PAYLOAD_LIMIT` Default byte bound for assembled SysEx payloads.
- `segment_format` Determine the format code for a packet's position in a transfer.
- `SysEx7Packet.new` Validate the fragment format and up to six seven-bit data bytes.
- `SysEx8Packet.new` Check the stream, fragment position and eight-bit payload.
- `MixedDataSet.new` Construct a header or payload for the selected data set.
- `FlexData.new` Validate the addressing, status and payload of a Flex Data packet.
- `StreamMessage.new` Validate a stream packet's format, status and data.
- `OpaquePacket.new` Check the word count and retain uninterpreted packet words.
- `Capabilities.new` Specify MIDI protocol support and simultaneous SysEx8 stream capacity.
- `DecodeOutput` One decoded message or a diagnostic with a word offset.
- `Decoder.new` Choose whether the decoder should retain unknown packets.
- `Assembler.new` Bound individual payloads, total bytes and simultaneous transfers.
- `offset` Number of words consumed so far.
- `feed_spanned` Decode words and retain the input range of each result.
- `StreamText` Text carried by stream messages.
- `Interrupted` A new transfer displaced an incomplete one.
- `UnexpectedContinuation` A continuation arrived without a matching start.
- `Aborted` The sender abandoned a transfer.
- `PayloadLimit` A payload exceeded the configured byte limit.
- `StreamLimit` Too many simultaneous streams require assembly.
- `MalformedText` The completed payload is invalid text.
- `TooManyPackets` The transfer exceeded the packet count limit.
- `Truncated` Input ended with an unfinished transfer.
- `AssemblyItem` Completed data or a diagnostic from assembly.
- `Data` Reassembled data ready for interpretation.
