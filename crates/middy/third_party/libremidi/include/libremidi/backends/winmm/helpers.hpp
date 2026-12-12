#pragma once
#include <libremidi/backends/winmm/error_domain.hpp>
#include <libremidi/detail/midi_api.hpp>

#include <libremidi/port_information.hpp>
#include <algorithm>
#include <string>

NAMESPACE_LIBREMIDI
{

// A numbered display name may have disappeared or been reassigned since
// enumeration. Never substitute a raw-name match for the selected snapshot.
inline bool matches_winmm_snapshot(const port_information& selected, const auto& ports)
{
  return std::ranges::count_if(ports, [&](const auto& current) {
    return current.port == selected.port && current.device == selected.device
           && current.port_name == selected.port_name
           && current.display_name == selected.display_name;
  }) == 1;
}

// Convert a nullptr-terminated wide string or ANSI-encoded string to UTF-8.
inline std::string ConvertToUTF8(const TCHAR* str)
{
  std::string u8str;
  const WCHAR* wstr = L"";
#if defined(UNICODE) || defined(_UNICODE)
  wstr = str;
#else
  // Convert from ANSI encoding to wide string
  int wlength = MultiByteToWideChar(CP_ACP, 0, str, -1, nullptr, 0);
  std::wstring wstrtemp;
  if (wlength)
  {
    wstrtemp.assign(wlength - 1, 0);
    MultiByteToWideChar(CP_ACP, 0, str, -1, &wstrtemp[0], wlength);
    wstr = &wstrtemp[0];
  }
#endif
  // Convert from wide string to UTF-8
  int length = WideCharToMultiByte(CP_UTF8, 0, wstr, -1, nullptr, 0, nullptr, nullptr);
  if (length)
  {
    u8str.assign(static_cast<std::string::size_type>(length - 1), 0);
    /*length =*/WideCharToMultiByte(CP_UTF8, 0, wstr, -1, &u8str[0], length, nullptr, nullptr);
  }
  return u8str;
}

}
