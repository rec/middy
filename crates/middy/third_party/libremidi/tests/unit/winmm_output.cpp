#include "../include_catch.hpp"
#include <libremidi/backends/winmm/helpers.hpp>

#include <array>

namespace
{
MMRESULT open_status = MMSYSERR_NOERROR;
int closes{};
DWORD sent{};
MMRESULT send_status{}, release_status{}, close_status{};
LPMIDIHDR prepared{};
MMRESULT WINAPI fake_prepare(HMIDIOUT, LPMIDIHDR header, UINT)
{
  prepared = header;
  return MMSYSERR_NOERROR;
}
MMRESULT WINAPI fake_send(HMIDIOUT, LPMIDIHDR, UINT) { return send_status; }
MMRESULT WINAPI fake_release(HMIDIOUT, LPMIDIHDR header, UINT)
{
  if (header != prepared)
    return MMSYSERR_INVALPARAM;
  if (release_status == MMSYSERR_NOERROR)
    prepared = nullptr;
  return release_status;
}

MMRESULT WINAPI fake_output_open(LPHMIDIOUT out, UINT, DWORD_PTR, DWORD_PTR, DWORD)
{
  if (open_status == MMSYSERR_NOERROR)
    *out = reinterpret_cast<HMIDIOUT>(1);
  return open_status;
}
MMRESULT WINAPI fake_output_close(HMIDIOUT)
{
  ++closes;
  return close_status;
}
MMRESULT WINAPI fake_short_message(HMIDIOUT, DWORD packet)
{
  sent = packet;
  return MMSYSERR_NOERROR;
}
}

// Only this translation unit substitutes device calls. Do not link the
// production backend's different inline definition into this executable.
#define midiOutPrepareHeader fake_prepare
#define midiOutLongMsg fake_send
#define midiOutUnprepareHeader fake_release
#define midiOutOpen fake_output_open
#define midiOutClose fake_output_close
#define midiOutShortMsg fake_short_message
#include <libremidi/backends/winmm/midi_out.hpp>
#undef midiOutPrepareHeader
#undef midiOutLongMsg
#undef midiOutUnprepareHeader
#undef midiOutOpen
#undef midiOutClose
#undef midiOutShortMsg

TEST_CASE("WinMM unopened and failed-open output does not close a handle", "[winmm]")
{
  closes = 0;
  {
    libremidi::midi_out_winmm output{{}, {}};
  }
  REQUIRE(closes == 0);
  open_status = MMSYSERR_ERROR;
  {
    libremidi::midi_out_winmm output{{}, {}};
    REQUIRE(output.do_open(0) != stdx::error{});
  }
  REQUIRE(closes == 0);
  open_status = MMSYSERR_NOERROR;
}

TEST_CASE("WinMM short output zeroes every unused DWORD byte", "[winmm]")
{
  open_status = MMSYSERR_NOERROR;
  closes = 0;
  {
    libremidi::midi_out_winmm output{{}, {}};
    REQUIRE(output.do_open(0) == stdx::error{});
    const std::array<uint8_t, 1> clock{0xf8};
    const std::array<uint8_t, 2> program{0xc0, 7};
    const std::array<uint8_t, 3> note{0x90, 60, 100};
    REQUIRE(output.send_message(clock.data(), clock.size()) == stdx::error{});
    REQUIRE(sent == 0x000000f8);
    REQUIRE(output.send_message(program.data(), program.size()) == stdx::error{});
    REQUIRE(sent == 0x000007c0);
    REQUIRE(output.send_message(note.data(), note.size()) == stdx::error{});
    REQUIRE(sent == 0x00643c90);
  }
  REQUIRE(closes == 1);
}

TEST_CASE("WinMM releases failed submissions and retains unresolved buffers", "[winmm]")
{
  open_status = send_status = release_status = close_status = MMSYSERR_NOERROR;
  libremidi::midi_out_winmm output{{}, {}};
  REQUIRE(output.do_open(0) == stdx::error{});
  const std::array<uint8_t, 3> dump{0xf0, 0x7d, 0xf7};
  send_status = MMSYSERR_ERROR;
  REQUIRE(output.send_message(dump.data(), dump.size()) != stdx::error{});
  REQUIRE(prepared == nullptr);
  send_status = MMSYSERR_NOERROR;
  SECTION("failed unprepare") { release_status = MMSYSERR_ERROR; }
  SECTION("driver never finishes") { release_status = MIDIERR_STILLPLAYING; }
  REQUIRE(output.send_message(dump.data(), dump.size()) != stdx::error{});
  REQUIRE(prepared != nullptr);
  REQUIRE(prepared->lpData[1] == 0x7d);
  REQUIRE(output.close_port() != stdx::error{});
  release_status = MMSYSERR_NOERROR;
  close_status = MMSYSERR_ERROR;
  REQUIRE(output.close_port() != stdx::error{});
  REQUIRE(prepared == nullptr);
  close_status = MMSYSERR_NOERROR;
  REQUIRE(output.close_port() == stdx::error{});
}
