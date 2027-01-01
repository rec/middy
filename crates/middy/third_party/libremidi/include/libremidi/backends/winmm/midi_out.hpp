#pragma once
#include <libremidi/backends/winmm/config.hpp>
#include <libremidi/backends/winmm/helpers.hpp>
#include <libremidi/backends/winmm/observer.hpp>
#include <libremidi/detail/midi_out.hpp>
#include <chrono>
#include <memory>

NAMESPACE_LIBREMIDI
{

class midi_out_winmm final
    : public midi1::out_api
    , public error_handler
{
public:
  struct
      : output_configuration
      , winmm_output_configuration
  {
  } configuration;

  midi_out_winmm(output_configuration&& conf, winmm_output_configuration&& apiconf)
      : configuration{std::move(conf), std::move(apiconf)}
  {
    this->client_open_ = stdx::error{};
  }

  ~midi_out_winmm() override
  {
    // Close a connection if it exists.
    if (midi_out_winmm::close_port() != stdx::error{})
      (void)pending.release(); // A direct C++ destructor cannot revoke driver ownership.
    this->client_open_ = std::errc::not_connected;
  }

  libremidi::API get_current_api() const noexcept override { return libremidi::API::WINDOWS_MM; }

  [[nodiscard]] stdx::error do_open(unsigned int portNumber)
  {
    if (outHandle)
      return std::errc::device_or_resource_busy;
    HMIDIOUT handle{};
    MMRESULT result = midiOutOpen(&handle, portNumber, 0, 0, CALLBACK_NULL);
    if (result != MMSYSERR_NOERROR)
    {
      libremidi_handle_error(
          configuration,
          "error creating Windows MM MIDI output "
          "port.");
      return from_mmerr(result);
    }

    outHandle = handle;
    return stdx::error{};
  }

  stdx::error open_port(const output_port& p, std::string_view) override
  {
    observer_winmm obs{{}, winmm_observer_configuration{}};
    auto ports = obs.get_output_ports();

    if (matches_winmm_snapshot(p, ports))
      return do_open(static_cast<unsigned int>(p.port));
    libremidi_handle_error(configuration, "port not found: " + p.port_name);
    return std::errc::invalid_argument;
  }

  stdx::error close_port() override
  {
    if (!outHandle)
      return stdx::error{};
    if (pending)
    {
      const auto status = midiOutUnprepareHeader(outHandle, &pending->header, sizeof(MIDIHDR));
      if (status != MMSYSERR_NOERROR)
      {
        libremidi_handle_warning(configuration, "WinMM SysEx buffer still owned by driver");
        return from_mmerr(status);
      }
      pending.reset();
    }
    auto result = midiOutClose(outHandle);
    if (result == MIDIERR_STILLPLAYING)
    {
      midiOutReset(outHandle);
      result = midiOutClose(outHandle);
    }
    if (result != MMSYSERR_NOERROR)
    {
      libremidi_handle_warning(
          configuration, "error closing Windows MM MIDI output port (midiOutClose).");
      return from_mmerr(result);
    }
    outHandle = nullptr;
    return stdx::error{};
  }

  stdx::error send_message(const unsigned char* message, size_t size) override
  {
    if (pending)
      return std::errc::device_or_resource_busy;
    if (size == 0)
    {
      libremidi_handle_warning(configuration, "message argument is empty!");
      return std::errc::invalid_argument;
    }

    if (message[0] == 0xF0)
    { // Sysex message

      if (size > MAXDWORD)
        return std::errc::message_size;
      auto transfer = std::make_unique<Transfer>();
      transfer->data.assign(message, message + size);
      auto& header = transfer->header;
      header.lpData = transfer->data.data();
      header.dwBufferLength = static_cast<DWORD>(size);
      auto result = midiOutPrepareHeader(outHandle, &header, sizeof(header));
      if (result != MMSYSERR_NOERROR)
        return from_mmerr(result);

      pending = std::move(transfer);
      result = midiOutLongMsg(outHandle, &header, sizeof(header));
      // Allow for a DIN wire transfer plus a bounded driver margin.
      const auto deadline = std::chrono::steady_clock::now() + std::chrono::seconds(2)
                            + std::chrono::microseconds(320LL * size);
      for (;;)
      {
        const auto status = midiOutUnprepareHeader(outHandle, &header, sizeof(header));
        if (status == MMSYSERR_NOERROR)
        {
          pending.reset();
          break;
        }
        if (status != MIDIERR_STILLPLAYING || std::chrono::steady_clock::now() >= deadline)
        {
          libremidi_handle_error(configuration, "WinMM SysEx buffer still owned by driver");
          return from_mmerr(status);
        }
        Sleep(1);
      }
      if (result != MMSYSERR_NOERROR)
        return from_mmerr(result);
    }
    else
    { // Channel or system message.

      // Make sure the message size isn't too big.
      if (size > 3)
      {
        libremidi_handle_warning(
            configuration,
            "message size is greater than 3 bytes "
            "(and not sysex)!");
        return std::errc::message_size;
      }

      // Pack MIDI bytes into double word.
      DWORD packet{};
      std::copy_n(message, size, (unsigned char*)&packet);

      // Send the message immediately.
      auto result = midiOutShortMsg(this->outHandle, packet);
      if (result != MMSYSERR_NOERROR)
      {
        libremidi_handle_error(configuration, "error sending MIDI message.");
        return from_mmerr(result);
      }
    }
    return stdx::error{};
  }

private:
  HMIDIOUT outHandle{}; // Handle to Midi Output Device
  struct Transfer
  {
    MIDIHDR header{};
    std::vector<char> data;
  };
  std::unique_ptr<Transfer> pending;
};

}
