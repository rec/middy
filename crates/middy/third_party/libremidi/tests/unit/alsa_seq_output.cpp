#include <libremidi/backends/alsa_seq/direct_output.hpp>
#include <libremidi/detail/ump_stream.hpp>

#include <catch2/catch_test_macros.hpp>
#include <vector>

TEST_CASE("ALSA sequencer write succeeds only when the event is written in full")
{
  libremidi::alsa_seq::direct_output output;
  std::string diagnostic;
  const auto report = [&](std::string_view message) { diagnostic = message; };
  constexpr auto event_size = 32;

  REQUIRE(output.write(event_size, [] { return event_size; }, report) == std::errc{});
  REQUIRE(diagnostic.empty());

  SECTION("short write")
  {
    REQUIRE(output.write(event_size, [] { return event_size - 1; }, report) == std::errc::io_error);
    REQUIRE(diagnostic.starts_with("ALSA sequencer send may be partial:"));
    REQUIRE(diagnostic.find("31 bytes; expected 32") != std::string::npos);
  }
  SECTION("nonblocking write error")
  {
    REQUIRE(
        output.write(event_size, [] { return -EAGAIN; }, report)
        == std::errc::resource_unavailable_try_again);
    REQUIRE(diagnostic.starts_with("ALSA sequencer send may be partial:"));
    REQUIRE(diagnostic.ends_with(std::to_string(-EAGAIN)));
  }
}

TEST_CASE("ALSA sequencer preparation errors identify whether submission started")
{
  libremidi::alsa_seq::direct_output output;
  std::string diagnostic;
  const auto report = [&](std::string_view message) { diagnostic = message; };

  output.preparation_failed("incomplete MIDI event", 2, report);
  REQUIRE(diagnostic.starts_with("ALSA sequencer send rejected:"));

  REQUIRE(output.write(28, [] { return 28; }, report) == std::errc{});
  output.preparation_failed("incomplete MIDI event", 2, report);
  REQUIRE(diagnostic.starts_with("ALSA sequencer send may be partial:"));
}

TEST_CASE("ALSA sequencer UMP output stops at the failed packet without retrying it")
{
  constexpr uint32_t first = 0x20903c40;
  constexpr uint32_t second = 0x40903d00;
  constexpr uint32_t third = 0x20903e40;
  constexpr uint32_t packets[] = {first, second, 0x40000000, third};
  std::vector<std::vector<uint32_t>> attempts;
  std::string diagnostic;
  const auto report = [&](std::string_view message) { diagnostic = message; };
  const auto send = [&](const uint32_t* words, std::size_t count) {
    libremidi::alsa_seq::direct_output output;
    return libremidi::segment_ump_stream(
        words, count,
        [&](const uint32_t* packet, int64_t bytes) {
          return output.write(
              32,
              [&] {
                attempts.emplace_back(packet, packet + bytes / sizeof(uint32_t));
                return packet[0] == second ? -ENOMEM : 32;
              },
              report);
        },
        nullptr);
  };

  REQUIRE(send(packets, std::size(packets)) != stdx::error{});
  REQUIRE(attempts == std::vector<std::vector<uint32_t>>{{first}, {second, packets[2]}});
  REQUIRE(diagnostic.starts_with("ALSA sequencer send may be partial:"));
  REQUIRE(diagnostic.ends_with(std::to_string(-ENOMEM)));

  REQUIRE(send(&third, 1) == stdx::error{});
  REQUIRE(attempts == std::vector<std::vector<uint32_t>>{{first}, {second, packets[2]}, {third}});
}
