#include <libremidi/config.hpp>
#include <libremidi/backends/winmm/error_domain.hpp>

#include <algorithm>
#include <cstdio>
#include <vector>

namespace
{
using callback = void(CALLBACK*)(HMIDIIN, UINT, DWORD_PTR, DWORD_PTR, DWORD_PTR);

// A driver with a single device, that can refuse to close.
struct open_device
{
  callback function{};
  DWORD_PTR instance{};
  std::vector<MIDIHDR*> queued;
};
std::vector<open_device> devices;
MMRESULT close_result{MMSYSERR_NOERROR};
MMRESULT unprepare_result{MMSYSERR_NOERROR};
unsigned closed{}, requeued{};

HMIDIIN handle(std::size_t i) { return reinterpret_cast<HMIDIIN>(i + 1); }
open_device& get(HMIDIIN h) { return devices[reinterpret_cast<std::size_t>(h) - 1]; }

MMRESULT open_input(HMIDIIN* in, UINT, DWORD_PTR function, DWORD_PTR instance, DWORD)
{
  devices.push_back({reinterpret_cast<callback>(function), instance, {}});
  *in = handle(devices.size() - 1);
  return MMSYSERR_NOERROR;
}
MMRESULT close_input(HMIDIIN)
{
  if (close_result == MMSYSERR_NOERROR)
    ++closed;
  return close_result;
}
MMRESULT prepare(HMIDIIN, MIDIHDR* h, UINT)
{
  h->dwFlags |= MHDR_PREPARED;
  return MMSYSERR_NOERROR;
}
MMRESULT unprepare(HMIDIIN, MIDIHDR* h, UINT)
{
  if (unprepare_result == MMSYSERR_NOERROR)
    h->dwFlags &= ~DWORD(MHDR_PREPARED);
  return unprepare_result;
}
MMRESULT add_buffer(HMIDIIN h, MIDIHDR* hdr, UINT)
{
  get(h).queued.push_back(hdr);
  ++requeued;
  return MMSYSERR_NOERROR;
}
MMRESULT succeed(HMIDIIN) { return MMSYSERR_NOERROR; }

void send_note(std::size_t i)
{
  devices[i].function(handle(i), MIM_DATA, devices[i].instance, 0x00403C90, 0);
}
void send_sysex(std::size_t i)
{
  auto* hdr = devices[i].queued.back();
  devices[i].queued.pop_back();
  const unsigned char bytes[]{0xF0, 0x7D, 0xF7};
  std::copy_n(bytes, 3, reinterpret_cast<unsigned char*>(hdr->lpData));
  hdr->dwBytesRecorded = 3;
  devices[i].function(
      handle(i), MIM_LONGDATA, devices[i].instance, reinterpret_cast<DWORD_PTR>(hdr), 0);
}

int failures{};
void check(bool ok, const char* what)
{
  if (!ok)
  {
    std::fprintf(stderr, "FAILED: %s\n", what);
    ++failures;
  }
}
}

// Compile the backend in its own test executable, without opening a user's device.
#define midiInOpen open_input
#define midiInClose close_input
#define midiInStart succeed
#define midiInStop succeed
#define midiInReset succeed
#define midiInPrepareHeader prepare
#define midiInUnprepareHeader unprepare
#define midiInAddBuffer add_buffer
#include <libremidi/backends/winmm/midi_in.hpp>

int main()
{
  using libremidi::from_mmerr;
  using libremidi::midi_in_winmm;
  const stdx::error ok{};
  unsigned messages{}, warnings{};
  midi_in_winmm* closing{};
  const auto conf = [&] {
    return libremidi::input_configuration{
        .on_message =
            [&](const libremidi::message&) {
      ++messages;
      if (closing)
        check(
            closing->close_port() == std::errc::operation_in_progress,
            "close from the callback is refused");
    },
        .on_warning = [&](auto&&...) { ++warnings; },
        .ignore_sysex = false};
  };

  {
    midi_in_winmm in{conf(), {}};
    check(in.do_open(0) == ok, "open");
    check(in.do_open(0) == std::errc::device_or_resource_busy, "open while open is refused");
    send_note(0);
    requeued = 0;
    send_sysex(0);
    check(messages == 2, "messages are received");
    check(requeued == 1, "a sysex buffer is queued again");
    check(in.close_port() == ok, "close");
    check(in.close_port() == ok, "second close is a no-op");
  }
  check(devices.size() == 1 && closed == 1 && warnings == 0, "one open, one close");

  // A self-close leaves the device usable until the control thread closes it.
  {
    midi_in_winmm in{conf(), {}};
    check(in.do_open(0) == ok, "open");
    closing = &in;
    requeued = 0;
    send_sysex(1);
    closing = nullptr;
    check(requeued == 1, "an open port still queues buffers after a refused self-close");
    check(in.close_port() == ok, "close on the control thread");
    check(in.do_open(0) == ok, "reopen after successful close");
  }
  check(devices.size() == 3 && closed == 3 && warnings == 0, "both are closed");

  // A failed close retains the driver-owned resources until a retry succeeds.
  devices.clear();
  closed = messages = 0;
  {
    midi_in_winmm in{conf(), {}};
    check(in.do_open(0) == ok, "open");
    close_result = unprepare_result = MIDIERR_STILLPLAYING;
    check(in.close_port() == from_mmerr(MIDIERR_STILLPLAYING), "a refused close is reported");
    check(warnings > 0, "a refused close is not silent");
    check(in.do_open(0) == std::errc::device_or_resource_busy, "reopen while close is pending");
    requeued = 0;
    send_note(0);
    send_sysex(0);
    check(messages == 0 && requeued == 0, "retired delivery stays suppressed");
    close_result = unprepare_result = MMSYSERR_NOERROR;
    check(in.close_port() == ok, "retry succeeds");
    check(in.do_open(0) == ok, "reopen after successful retry");
    send_note(1);
    check(messages == 1, "the new device is heard");
  }
  check(closed == 2, "both devices close successfully");

  // Destructor fallback keeps memory valid for late driver callbacks.
  devices.clear();
  messages = warnings = 0;
  {
    midi_in_winmm in{conf(), {}};
    check(in.do_open(0) == ok, "open");
    close_result = MMSYSERR_NOMEM;
  }
  send_note(0);
  send_sysex(0);
  check(messages == 0, "no message once destroyed");
  check(warnings == 1, "a refused close in the destructor is not silent");

  if (failures == 0)
    std::puts("WinMM input: failed close can be retried and retired callbacks are ignored");
  return failures == 0 ? 0 : 1;
}
