#include "../include_catch.hpp"

#include <libremidi/backends/coremidi/observer.hpp>

#include <limits>

namespace
{
OSStatus property_status = noErr;
SInt32 property_value{};
CFStringRef property_string{};
}

extern "C" OSStatus MIDIEndpointGetEntity(MIDIEndpointRef, MIDIEntityRef* entity)
{
  *entity = 0;
  return noErr;
}

extern "C" OSStatus MIDIEntityGetDevice(MIDIEntityRef, MIDIDeviceRef*)
{
  return kMIDIObjectNotFound;
}

extern "C" OSStatus MIDIClientDispose(MIDIClientRef)
{
  return noErr;
}

extern "C" OSStatus MIDIObjectGetIntegerProperty(MIDIObjectRef, CFStringRef, SInt32* out_value)
{
  if (property_status == noErr)
    *out_value = property_value;
  return property_status;
}

extern "C" OSStatus MIDIObjectGetStringProperty(MIDIObjectRef, CFStringRef, CFStringRef* out_value)
{
  if (property_status == noErr)
  {
    *out_value = property_string;
    if (property_string)
      CFRetain(property_string);
  }
  return property_status;
}

TEST_CASE("CoreMIDI integer properties preserve successful values", "[coremidi]")
{
  property_status = noErr;
  libremidi::observer_core observer{{.track_virtual = true}, {}};
  for (const SInt32 value :
       {0, 1, -1, std::numeric_limits<SInt32>::min(), std::numeric_limits<SInt32>::max()})
  {
    property_value = value;
    const auto port = observer.to_port_info<libremidi::input_port>(42);
    REQUIRE(port);
    CHECK(port->port == std::bit_cast<uint32_t>(value));
  }
}

TEST_CASE("CoreMIDI reports failed port ID queries", "[coremidi]")
{
  property_status = kMIDIObjectNotFound;
  std::vector<std::string> errors;
  libremidi::observer_core observer{
      {.on_error = [&](std::string_view text,
                       const libremidi::source_location&) { errors.emplace_back(text); },
       .track_virtual = true},
      {}};
  REQUIRE_FALSE(observer.to_port_info<libremidi::input_port>(42));
  REQUIRE_FALSE(observer.to_port_info<libremidi::output_port>(43));
  const auto status = std::to_string(kMIDIObjectNotFound);
  REQUIRE(
      errors
      == std::vector<std::string>{
          "could not read CoreMIDI port unique ID (object=42, OSStatus=" + status + ")",
          "could not read CoreMIDI port unique ID (object=43, OSStatus=" + status + ")"});
}

TEST_CASE("CoreMIDI name properties preserve complete UTF-8 data", "[coremidi]")
{
  property_status = noErr;
  for (const std::string value :
       {std::string{}, std::string{"port"}, std::string(512, 'a'), std::string(256, 'a') + "é🎹",
        std::string{"a\0b", 3}})
  {
    const auto string = libremidi::toCFString(value);
    REQUIRE(string);
    property_string = string.get();
    const auto retained = CFGetRetainCount(property_string);
    CHECK(libremidi::get_string_property(0, kMIDIPropertyName) == value);
    CHECK(CFGetRetainCount(property_string) == retained);
    property_string = nullptr;
  }
}

TEST_CASE("CoreMIDI failed name queries and conversions return no string", "[coremidi]")
{
  property_status = kMIDIObjectNotFound;
  CHECK(libremidi::get_string_property(0, kMIDIPropertyName).empty());

  property_status = noErr;
  property_string = nullptr;
  CHECK(libremidi::get_string_property(0, kMIDIPropertyName).empty());

  // An unpaired UTF-16 surrogate cannot be encoded as valid UTF-8 with lossByte=0.
  const UniChar unpaired = 0xD800;
  const libremidi::CFString_handle string{CFStringCreateWithCharacters(nullptr, &unpaired, 1)};
  REQUIRE(string);
  property_string = string.get();
  const auto retained = CFGetRetainCount(property_string);
  CHECK(libremidi::get_string_property(0, kMIDIPropertyName).empty());
  CHECK(CFGetRetainCount(property_string) == retained);
  property_string = nullptr;
}
