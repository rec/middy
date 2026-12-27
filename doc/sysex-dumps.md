# Back up and restore an instrument

Enable SysEx on the instrument and connect MIDI in both directions. This
example expects one Yamaha VL70-m. Put it in Voice mode and adjust the
port names to match your setup.

```python
import middy as md

receiver = md.Input()
output = md.Output()
source, = (p for p in receiver.ports() if 'VL70' in p.name)
target, = (p for p in output.ports() if 'VL70' in p.name)
with receiver.connect(source), output.connect(target):
    result = md.sysex.dump_sysex(receiver, output)
    if result.complete:
        md.write(result.messages, 'backup.syx')
    else:
        print(result.status, result.reason)
```

Keep your previous backup if the request fails. A partial reply can still
contain messages.

In the Python and Rust APIs, `message_limit` counts messages.
`payload_limit` bounds one SysEx payload in bytes and `byte_limit` bounds
the total bytes. Python accepts byte quantities such as `"1 MiB"`.
The UMP assembler (`ump.Assembler` in Python and `ump::Assembler` in Rust)
has its own `stream_limit` for simultaneous packet assemblies.

## Choose a backup method

The default request covers these data. Follow the manual links for device settings.

- [VL70-m](https://data.yamaha.com/files/download/other_assets/7/314687/VL70mG2.pdf) saves system settings, six custom voices and 64 internal voices. Save edits first.
- [VT-4](https://static.roland.com/assets/media/pdf/VT-4_MIDI_Imple_eng01_W.pdf) saves system settings, temporary and user patches and effects.
- [DeepMind 12](https://dolibarr-new-prod.madridhifi.com/crm/documents/produit/0/5/10110750/photos/pdf/1/manual-instrucciones-behringer-deepmind-12.pdf) needs `model='behringer/deepmind-12'` and the matching device ID. Save edits before requesting all eight banks and global settings.
- [minilogue xd](https://www.korg.com/us/support/download/manual/0/811/4440/) and [Prophet Rev2](https://www.sequential.com/wp-content/uploads/2021/02/Prophet-Rev2-Users-Guide-1.2.4.pdf) require `scope='current'` or `scope='system'`. A matching minilogue reply has status `unverified` and `complete=False`. Check it manually and save it separately if you accept the capture. Rev2 global replies cannot be loaded directly.

For a manual dump, start capture before sending from the instrument.
For example, choose SysEx Send on a Digitakt while this runs.

```python
import middy as md

receiver = md.Input()
port, = (p for p in receiver.ports() if 'Digitakt' in p.name)
with receiver.connect(port):
    result = md.sysex.dump_sysex(receiver, model='elektron/digitakt')
    print(result.status, result.reason)
```

Only keep a manual capture if its status is `unverified` and you accept
that it may be incomplete. Save it separately
with `md.write(result.messages, 'manual.syx')`. A [Digitakt](https://www.elektron.se/wp-content/uploads/2025/07/Digitakt-User-Manual_ENG_OS1.52A_250708.pdf)
dump excludes samples. On [Peak](https://userguides.novationmusic.com/hc/en-gb/articles/25494693870354-Novation-Peak-in-detail) use Backup and
`novation/peak`. On [Subsequent 37](https://cdn.inmusicbrands.com/Moog/Subsequent37/Subsequent_37_Manual_0.pdf) use MIDI Menu, SysEx
and `moog/subsequent-37`.

## Restore

**Restoring can overwrite presets.** Confirm the backup belongs to the
intended instrument. Enable SysEx reception, check the required delay and
replace `VL70 Synth` with the exact output port name. The name must identify one port.

```python
import middy as md

SYSEX_WAIT = '100 ms'
# This depends entirely on your manufacturer and model, and can vary from
# a few milliseconds to a second and conceivably more.
# Check your manual!

output = md.Output()
target, = (p for p in output.ports() if p.name == 'VL70 Synth')
with md.Reader('backup.syx') as backup, output.connect(target):
    output.send(md.events.with_gap(backup, SYSEX_WAIT))
```

`with_gap` waits after each message, including the last one.
