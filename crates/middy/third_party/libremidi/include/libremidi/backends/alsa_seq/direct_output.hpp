#pragma once
#include <libremidi/error.hpp>

#include <string>

NAMESPACE_LIBREMIDI::alsa_seq
{

struct direct_output
{
  void preparation_failed(std::string_view reason, int64_t result, const auto& report) const
  {
    report(
        std::string(submission_attempted ? "ALSA sequencer send may be partial: "
                                         : "ALSA sequencer send rejected: ")
        + std::string(reason) + " (result " + std::to_string(result) + ")");
  }

  std::errc write(int64_t expected, const auto& submit, const auto& report)
  {
    // A direct write may fail after dispatch to a subscriber has started.
    submission_attempted = true;
    const auto result = submit();
    if (result == expected)
      return {};

    if (result < 0)
    {
      report("ALSA sequencer send may be partial: direct write returned " + std::to_string(result));
      return from_errc(result);
    }

    report(
        "ALSA sequencer send may be partial: direct write returned " + std::to_string(result)
        + " bytes; expected " + std::to_string(expected));
    return std::errc::io_error;
  }

private:
  bool submission_attempted{};
};
}
