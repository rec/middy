#pragma once
#include <libremidi/backends/winmm/config.hpp>
#include <libremidi/backends/winmm/helpers.hpp>
#include <libremidi/backends/winmm/observer.hpp>
#include <libremidi/detail/callback_lifetime.hpp>
#include <libremidi/detail/midi_in.hpp>
#include <libremidi/detail/midi_stream_decoder.hpp>

#include <memory>
#include <utility>
#include <vector>

NAMESPACE_LIBREMIDI
{

class midi_in_winmm final
    : public midi1::in_api
    , public error_handler
{
  // A user callback that throws would otherwise leave the critical section
  // owned, and the destructor would then delete an owned one.
  struct scoped_leave
  {
    explicit scoped_leave(CRITICAL_SECTION& c) noexcept
        : cs{c}
    {
    }
    ~scoped_leave() { LeaveCriticalSection(&cs); }

    scoped_leave(const scoped_leave&) = delete;
    scoped_leave& operator=(const scoped_leave&) = delete;

    CRITICAL_SECTION& cs;
  };

  // What the driver knows about an open device: the callback only gets this, and
  // the headers point into it. If the driver refuses to close the device, it can
  // go on using both for as long as the process lives, whatever happens to the
  // midi_in: they are then left to it.
  struct connection : std::enable_shared_from_this<connection>
  {
    explicit connection(const input_configuration& conf, DWORD buffer_size)
        : configuration{conf}
        , buffer_size{buffer_size}
    {
      callbacks.retire();
    }

    struct buffer
    {
      MIDIHDR header{};
      std::unique_ptr<char[]> data;
    };

    connection(const connection&) = delete;
    connection& operator=(const connection&) = delete;

    // Delivery state is owned by the connection, so a callback still running
    // after failed destructor cleanup never has to access the destroyed backend.
    const input_configuration configuration;
    const DWORD buffer_size;
    HMIDIIN handle{};
    std::vector<buffer> sysexBuffer;
    callback_lifetime callbacks;
    midi1::input_state_machine processing{configuration};
  };

public:
  struct
      : input_configuration
      , winmm_input_configuration
  {
  } configuration;

  explicit midi_in_winmm(input_configuration&& conf, winmm_input_configuration&& apiconf)
      : configuration{std::move(conf), std::move(apiconf)}
  {
    if (!InitializeCriticalSectionAndSpinCount(&(this->_mutex), 0x00000400))
    {
      libremidi_handle_error(configuration, "InitializeCriticalSectionAndSpinCount failed.");

      this->client_open_ = std::errc::too_many_files_open;
      return;
    }

    this->client_open_ = stdx::error{};
  }

  ~midi_in_winmm() override
  {
    // Close a connection if it exists.
    if (midi_in_winmm::close_port() != stdx::error{} && device)
    {
      device->callbacks.retire();
      if (device->handle)
        leak(device);
    }

    if (this->client_open_ == stdx::error{})
      DeleteCriticalSection(&(this->_mutex));
  }

  libremidi::API get_current_api() const noexcept override { return libremidi::API::WINDOWS_MM; }

  stdx::error do_open(std::size_t portNumber)
  {
    if (this->device)
    {
      libremidi_handle_error(configuration, "Windows MM MIDI input port is still open.");
      return std::errc::device_or_resource_busy;
    }

    auto opened = std::make_shared<connection>(
        configuration, static_cast<DWORD>(configuration.sysex_buffer_size));
    MMRESULT result = midiInOpen(
        &opened->handle, portNumber, std::bit_cast<DWORD_PTR>(&midiInputCallback),
        std::bit_cast<DWORD_PTR>(opened.get()), CALLBACK_FUNCTION);
    if (result != MMSYSERR_NOERROR)
    {
      libremidi_handle_error(configuration, "error creating Windows MM MIDI input port.");
      return from_mmerr(result);
    }
    this->device = std::move(opened);
    const HMIDIIN handle = this->device->handle;
    auto& sysexBuffer = this->device->sysexBuffer;

    // Allocate and init the sysex buffers.
    const auto bufferCount = static_cast<std::size_t>(configuration.sysex_buffer_count);
    sysexBuffer.resize(bufferCount);
    for (std::size_t i = 0; i < bufferCount; ++i)
    {
      // WinMM requires the reserved members to be zeroed.
      auto& slot = sysexBuffer[i];
      auto* const hdr = &slot.header;
      slot.data = std::make_unique<char[]>(device->buffer_size);
      hdr->lpData = slot.data.get();
      hdr->dwBufferLength = device->buffer_size;

      result = midiInPrepareHeader(handle, hdr, sizeof(MIDIHDR));
      if (result != MMSYSERR_NOERROR)
      {
        libremidi_handle_error(
            configuration,
            "error starting Windows MM MIDI input port "
            "(PrepareHeader).");
        midi_in_winmm::close_port();
        return from_mmerr(result);
      }

      // Register the buffer.
      result = midiInAddBuffer(handle, hdr, sizeof(MIDIHDR));
      if (result != MMSYSERR_NOERROR)
      {
        libremidi_handle_error(
            configuration,
            "error starting Windows MM MIDI input port "
            "(AddBuffer).");
        midi_in_winmm::close_port();
        return from_mmerr(result);
      }
    }

    // Everything the callback may touch is now in place.
    midi_start_timestamp = std::chrono::steady_clock::now();
    this->device->callbacks.resume();

    result = midiInStart(handle);
    if (result != MMSYSERR_NOERROR)
    {
      libremidi_handle_error(configuration, "error starting Windows MM MIDI input port.");
      midi_in_winmm::close_port();
      return from_mmerr(result);
    }

    return stdx::error{};
  }

  stdx::error open_port(const input_port& p, std::string_view) override
  {
    observer_winmm obs{{}, winmm_observer_configuration{}};
    auto ports = obs.get_input_ports();

    if (matches_winmm_snapshot(p, ports))
      return do_open(p.port);
    libremidi_handle_error(configuration, "port not found: " + p.port_name);
    return std::errc::invalid_argument;
  }

  stdx::error close_port() override
  {
    // Both midi_in::close_port() and ~midi_in_winmm() end up here, and the port
    // may never have been opened at all - in which case _mutex may not even
    // have been initialized, so this check has to come before the locking.
    if (!this->device)
      return stdx::error{};
    if (!this->device->callbacks.begin_close())
      return std::errc::operation_in_progress;

    EnterCriticalSection(&(this->_mutex));
    const scoped_leave leave{this->_mutex};
    return do_close();
  }

private:
  // Closes the device and releases the sysex buffers.
  //
  // The buffers are only freed once midiInClose() succeeded: for as long as the
  // device is open, the driver - and midiInputCallback(), which requeues them -
  // can still hand them back to WinMM. Freeing them any earlier lets the driver
  // write into freed memory, which surfaces much later as heap corruption in an
  // unrelated allocation.
  //
  // Keep the connection through a failed close so a checked caller can retry.
  //
  // Must be called with _mutex held.
  stdx::error do_close()
  {
    const auto& closed = this->device;
    const HMIDIIN handle = closed->handle;
    if (handle)
    {
      midiInStop(handle);
      midiInReset(handle);
    }

    // Sleep(1) lasts a timer tick, ~15.6ms unless something in the process
    // raised the resolution, so bound the teardown by a deadline rather than by
    // a number of tries.
    const auto deadline = std::chrono::steady_clock::now() + close_timeout;

    // Let callbacks finish before unpreparing headers whenever possible.
    // A timeout still permits native close because the connection retains
    // the buffers until the final drain.
    if (handle)
      closed->callbacks.wait_until(deadline);

    const auto retry_while_playing = [deadline](auto&& fn) {
      for (;;)
      {
        const MMRESULT res = fn();
        if (res != MIDIERR_STILLPLAYING || std::chrono::steady_clock::now() >= deadline)
          return res;
        Sleep(1);
      }
    };

    for (auto& slot : closed->sysexBuffer)
    {
      // do_open() may have failed halfway through preparing the buffers.
      auto* const hdr = &slot.header;
      if (!handle || !(hdr->dwFlags & MHDR_PREPARED))
        continue;

      const MMRESULT res = retry_while_playing(
          [&] { return midiInUnprepareHeader(handle, hdr, sizeof(MIDIHDR)); });

      if (res != MMSYSERR_NOERROR)
        libremidi_handle_warning(
            configuration,
            "error closing Windows MM MIDI input "
            "port (midiInUnprepareHeader).");
    }

    const MMRESULT close_res
        = handle ? retry_while_playing([&] { return midiInClose(handle); }) : MMSYSERR_NOERROR;

    if (close_res != MMSYSERR_NOERROR)
    {
      libremidi_handle_warning(
          configuration,
          "error closing Windows MM MIDI input "
          "port (midiInClose).");
      return from_mmerr(close_res);
    }

    closed->handle = nullptr;

    // Unregister the native source before the final drain so it cannot start
    // another callback between a successful drain and releasing the context.
    if (!closed->callbacks.wait_until(deadline))
    {
      libremidi_handle_warning(
          configuration,
          "timed out waiting for the Windows MM MIDI input "
          "callback.");
      return std::errc::timed_out;
    }

    this->device.reset();
    return stdx::error{};
  }

  static void leak(const std::shared_ptr<connection>& device)
  {
    new std::shared_ptr<connection>{device};
  }

  timestamp absolute_timestamp() const noexcept override
  {
    return std::chrono::duration_cast<std::chrono::nanoseconds>(
               std::chrono::steady_clock::now() - midi_start_timestamp)
        .count();
  }

  static constexpr int bytes_for_message(uint8_t status)
  {
    if (status < 0xC0)
      return 3;
    else if (status < 0xE0)
      return 2;
    else if (status < 0xF0)
      return 3;

    switch (status)
    {
      // System common
      case 0xF1: // MIDI time code quarter frame
        return 2;
      case 0xF2: // Song position pointer
        return 3;
      case 0xF3: // Song select
        return 2;
      case 0xF6: // Tune request
        return 1;

      // System real-time
      case 0xF8: // Timing clock
      case 0xFA: // Start
      case 0xFB: // Continue
      case 0xFC: // Stop
      case 0xFE: // Active sensing
      case 0xFF: // Reset
        return 1;

      // 0xF0 and 0xF7 are sysex, which does not come through MIM_DATA; 0xF4,
      // 0xF5, 0xF9 and 0xFD are undefined.
      default:
        return 0;
    }
  }

  static void CALLBACK midiInputCallback(
      HMIDIIN hmin, UINT inputStatus, DWORD_PTR instancePtr, DWORD_PTR midiMessage,
      DWORD_PTR timestamp)
  {
    if (inputStatus != MIM_ERROR && inputStatus != MIM_DATA && inputStatus != MIM_LONGDATA
        && inputStatus != MIM_LONGERROR)
      return;

    // The user code called below may close the port: keep the connection alive
    // until the guard is released.
    const auto device = reinterpret_cast<connection*>(instancePtr)->shared_from_this();

    const callback_lifetime::scope guard{device->callbacks};
    if (!guard.accepts_delivery())
      return;

    static constexpr timestamp_backend_info timestamp_info{
        .has_absolute_timestamps = true,
        .absolute_is_monotonic = false,
        .has_samples = false,
    };

    const auto to_ns = [timestamp] { return static_cast<int64_t>(timestamp) * 1'000'000; };

    if (inputStatus == MIM_ERROR)
    {
      error_handler{}.libremidi_handle_error(device->configuration, "WinMM invalid input message");
      return;
    }
    if (inputStatus == MIM_DATA)
    {
      // Channel or system message
      uint8_t message[sizeof(DWORD_PTR)];
      memcpy(message, &midiMessage, sizeof(DWORD_PTR));

      // Make sure the first byte is a status byte.
      if (message[0] & 0x80)
      {
        device->processing.on_bytes(
            {message, message + bytes_for_message(message[0])},
            device->processing.timestamp<timestamp_info>(to_ns, 0));
      }
      return;
    }

    // Sysex message ( MIM_LONGDATA or MIM_LONGERROR )
    auto* const sysex = reinterpret_cast<MIDIHDR*>(midiMessage);

    // Recognize the driver-provided pointer before dereferencing it.
    const auto slot = std::ranges::find_if(device->sysexBuffer, [=](const auto& candidate) {
      return &candidate.header == sysex;
    });
    if (slot == device->sysexBuffer.end() || sysex->lpData != slot->data.get()
        || sysex->dwBytesRecorded > device->buffer_size || sysex->dwBufferLength != device->buffer_size)
    {
      error_handler{}.libremidi_handle_error(device->configuration, "WinMM invalid SysEx buffer");
      return;
    }

    const auto recorded = sysex->dwBytesRecorded;
    if (inputStatus == MIM_LONGERROR)
    {
      device->processing.reset();
      error_handler{}.libremidi_handle_error(device->configuration, "WinMM lost SysEx input");
    }
    else if (!device->configuration.ignore_sysex)
    {
      if (recorded > 0)
      {
        const auto sysex_bytes = reinterpret_cast<uint8_t*>(sysex->lpData);

        device->processing.on_bytes(
            {sysex_bytes, sysex_bytes + recorded},
            device->processing.timestamp<timestamp_info>(to_ns, 0));
      }
    }

    // The WinMM API requires that the sysex buffer be requeued after
    // input of each sysex message.  Even if we are ignoring sysex
    // messages, we still need to requeue the buffer in case the user
    // decides to not ignore sysex messages in the future.  However,
    // it seems that WinMM calls this function with an empty sysex
    // buffer when an application closes and in this case, we should
    // avoid requeueing it, else the computer suddenly reboots after
    // one or two minutes.
    //
    // Delivery may have been retired while user code was running.
    if (guard.accepts_delivery() && recorded > 0)
    {
      if (midiInAddBuffer(hmin, sysex, sizeof(MIDIHDR)) != MMSYSERR_NOERROR)
      {
        error_handler{}.libremidi_handle_error(
            device->configuration, "WinMM could not requeue SysEx input");
      }
    }
  }

  // Total budget for a teardown, which runs on whichever thread closes the
  // port - often the UI one.
  static constexpr std::chrono::milliseconds close_timeout{50};

  std::shared_ptr<connection> device; // Null when the port is closed

  // [Patrice] see
  // https://groups.google.com/forum/#!topic/mididev/6OUjHutMpEo
  CRITICAL_SECTION _mutex;

  std::chrono::steady_clock::time_point midi_start_timestamp;
};

}
