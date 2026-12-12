//! Device-free, fixed-size release-build measurements. No timing assertions.
use middy::archive::{Record, Writer};
use middy::codecs::{self, DecodeItem, Decoder};
use middy::messages::{Command, ControlChange, Message, ParameterSet, PrimitiveMessage, SysEx};
use std::hint::black_box;
use std::time::Instant;

fn measure(name: &str, operations: usize, mut action: impl FnMut()) {
    let samples: Vec<_> = (0..7)
        .map(|_| {
            let start = Instant::now();
            action();
            start.elapsed().as_nanos()
        })
        .collect();
    let total: u128 = samples.iter().sum();
    println!("{{\"measurement\":\"{name}\",\"operations_per_batch\":{operations},\"batch_wall_ns\":{samples:?},\"operations_per_second\":{}}}", operations as f64 * 7e9 / total as f64);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let message = ControlChange::new(7, 127).and_then(|m| m.with_channel(1))?;
    let wire = message.encode().unwrap().repeat(2048);
    measure("rust_cc_decode", 2048, || {
        let values = Decoder::default().feed(black_box(&wire));
        assert_eq!(values.len(), 2048);
        assert!(values.iter().all(|v| matches!(v, DecodeItem::Message(_))));
        black_box(values);
    });
    let command = ParameterSet::new(1234, 12345)
        .and_then(|m| m.with_family(middy::controls::ParameterFamily::Nrpn))
        .and_then(|m| m.with_resolution(14))
        .and_then(|m| m.with_channel(1))?;
    measure("rust_nrpn_expand_encode", 2048, || {
        for _ in 0..2048 {
            let parts = black_box(&command).expand().unwrap();
            assert_eq!(parts.len(), 6);
            assert_eq!(
                parts
                    .iter()
                    .map(|p| black_box(p.encode().unwrap()).len())
                    .sum::<usize>(),
                18
            );
        }
    });
    for size in [1024, 65536, 1048576] {
        let sysex = SysEx::new(vec![0x7d; size])?;
        let encoded = codecs::encode(&sysex).unwrap();
        measure(&format!("rust_sysex_{size}_bytes"), size, || {
            let mut decoder = Decoder::default();
            let mut count = 0;
            for chunk in black_box(&encoded).chunks(1024) {
                for item in decoder.feed(chunk) {
                    assert!(matches!(item, DecodeItem::Message(_)));
                    count += 1;
                    black_box(item);
                }
            }
            assert_eq!(count, 1);
            assert!(decoder.finish().is_empty());
        });
    }
    let event = Record::Event(Box::new(message.with_stream("keys")?.into()));
    let stream = Record::Stream {
        id: "keys".into(),
        label: String::new(),
        clock_identity: None,
    };
    let dump = SysEx::new(vec![0x7d; 1 << 20])?.with_stream("keys")?;
    measure("rust_sysex_fanout", 32, || {
        let copies: Vec<_> = (0..32).map(|_| black_box(&dump).clone()).collect();
        black_box(copies);
    });
    let large = Record::Event(Box::new(dump.into()));
    for (name, record, count) in [
        ("rust_archive_cc", &event, 65_536),
        ("rust_archive_sysex", &large, 8),
    ] {
        measure(name, count, || {
            let mut bytes = Vec::new();
            let mut writer = Writer::new(&mut bytes, 2 << 20).unwrap();
            writer.write(&stream).unwrap();
            for _ in 0..count {
                writer.write(black_box(record)).unwrap();
            }
            writer.finish(true, "").unwrap();
            black_box(bytes);
        });
    }
    Ok(())
}
