// Sproutyard stand-in headset: a SteamVR driver that shows one headset, worn, and two
// Index-style controllers, all moved by `sproutyard standin` over 127.0.0.1 (decision 0910).
//
// The structure follows Valve's simplehmd and simplecontroller sample drivers (OpenVR SDK,
// BSD-3-Clause, see LICENSE-openvr); the code is written for this driver.
//
// Ownership: one static Provider owns everything (the socket, the reader thread, the three
// devices). SteamVR holds raw pointers to the Provider and the devices from Init until Cleanup,
// so they never move or free before Cleanup. The reader thread and SteamVR's threads share
// only `Link` below, under its mutex.
//
// Safety for a real headset: Init refuses (HmdNotFound) unless the player's marker file is
// fresh, so with the player stopped SteamVR loads its other drivers as if this one were absent.

#include <openvr_driver.h>

#include "udp.h"

#include <atomic>
#include <chrono>
#include <cmath>
#include <cstddef>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <mutex>
#include <string>
#include <sys/stat.h>
#include <thread>

#if defined( _WIN32 )
#define STANDIN_EXPORT extern "C" __declspec( dllexport )
#else
#define STANDIN_EXPORT extern "C" __attribute__( ( visibility( "default" ) ) )
#endif

namespace
{

using Clock = std::chrono::steady_clock;

// ---- The wire format (crates/engine-standin/src/wire.rs is the reference) ----

const size_t FRAME_BYTES = 152;
const size_t STATUS_BYTES = 40;
const size_t HAPTIC_BYTES = 24;
const uint16_t VERSION = 1;
const uint16_t KIND_FRAME = 1, KIND_STATUS = 2, KIND_HAPTIC = 3;

struct Pose
{
	float p[ 3 ];
	float q[ 4 ]; // x, y, z, w
	bool tracked;
};

struct Controls
{
	float trigger, squeeze, sx, sy;
	uint32_t buttons; // bit 0 stick click, 1 primary (A), 2 secondary (B), 3 menu (system)
};

struct Frame
{
	uint32_t seq;
	bool worn;
	Pose head;
	Pose hand[ 2 ];
	Controls ctl[ 2 ];
};

// Little-endian reads by memcpy: every target (x64, ARM64) is little-endian, and memcpy
// avoids unaligned access and aliasing problems.
float f32_at( const uint8_t *b, size_t at )
{
	float v;
	memcpy( &v, b + at, 4 );
	return std::isfinite( v ) ? v : 0.0f; // a NaN pose would poison SteamVR's prediction
}
uint32_t u32_at( const uint8_t *b, size_t at )
{
	uint32_t v;
	memcpy( &v, b + at, 4 );
	return v;
}
void put_header( uint8_t *b, uint16_t kind )
{
	memcpy( b, "SYSI", 4 );
	memcpy( b + 4, &VERSION, 2 );
	memcpy( b + 6, &kind, 2 );
}

Pose pose_at( const uint8_t *b, size_t at )
{
	Pose p;
	for ( int i = 0; i < 3; i++ )
		p.p[ i ] = f32_at( b, at + 4 * i );
	for ( int i = 0; i < 4; i++ )
		p.q[ i ] = f32_at( b, at + 12 + 4 * i );
	p.tracked = u32_at( b, at + 28 ) != 0;
	return p;
}

// A whole frame of this version, or false (the datagram is dropped and counted).
bool decode_frame( const uint8_t *b, size_t n, Frame *f )
{
	uint16_t version, kind;
	if ( n != FRAME_BYTES || memcmp( b, "SYSI", 4 ) != 0 )
		return false;
	memcpy( &version, b + 4, 2 );
	memcpy( &kind, b + 6, 2 );
	if ( version != VERSION || kind != KIND_FRAME )
		return false;
	f->seq = u32_at( b, 8 );
	f->worn = ( u32_at( b, 12 ) & 1 ) != 0;
	f->head = pose_at( b, 16 );
	for ( int h = 0; h < 2; h++ )
	{
		size_t at = 48 + 52 * h;
		f->hand[ h ] = pose_at( b, at );
		Controls &c = f->ctl[ h ];
		c.trigger = f32_at( b, at + 32 );
		c.squeeze = f32_at( b, at + 36 );
		c.sx = f32_at( b, at + 40 );
		c.sy = f32_at( b, at + 44 );
		c.buttons = u32_at( b, at + 48 );
	}
	return true;
}

// ---- The marker: the player's "switched on" file ----

const long MARKER_FRESH_SECONDS = 10;

std::string marker_path()
{
	if ( const char *p = getenv( "SPROUTYARD_STANDIN_MARKER" ) )
		return p;
#ifdef _WIN32
	if ( const char *p = getenv( "LOCALAPPDATA" ) )
		return std::string( p ) + "\\Sproutyard\\standin.txt";
#else
	if ( const char *p = getenv( "XDG_STATE_HOME" ) )
		return std::string( p ) + "/sproutyard/standin.txt";
	if ( const char *p = getenv( "HOME" ) )
		return std::string( p ) + "/.local/state/sproutyard/standin.txt";
#endif
	return "";
}

// The port named by a fresh marker, or 0 when there is none, it is stale or it is malformed.
uint16_t fresh_marker_port( std::string *why )
{
	std::string path = marker_path();
	struct stat st;
	if ( path.empty() || stat( path.c_str(), &st ) != 0 )
	{
		*why = "no marker file (sproutyard standin is not running)";
		return 0;
	}
	long age = static_cast< long >( time( nullptr ) - st.st_mtime );
	if ( age > MARKER_FRESH_SECONDS || age < -MARKER_FRESH_SECONDS )
	{
		*why = "marker file is stale";
		return 0;
	}
	FILE *f = fopen( path.c_str(), "r" );
	if ( !f )
	{
		*why = "marker file unreadable";
		return 0;
	}
	char line[ 128 ];
	unsigned port = 0;
	bool header = false;
	while ( fgets( line, sizeof line, f ) )
	{
		if ( strncmp( line, "sproutyard-standin 1", 20 ) == 0 )
			header = true;
		else if ( sscanf( line, "port %u", &port ) == 1 )
			break;
	}
	fclose( f );
	if ( !header || port == 0 || port > 65535 )
	{
		*why = "marker file malformed";
		return 0;
	}
	return static_cast< uint16_t >( port );
}

// ---- The link to the player ----

// What the reader thread last received. Everything here is under `m`.
struct Link
{
	std::mutex m;
	Frame latest = {};
	Frame previous = {};
	Clock::time_point latest_at, previous_at;
	bool have = false;
	sockaddr_in peer = {};
	bool have_peer = false;
	uint32_t frames = 0;
	uint32_t dropped = 0;
};

// After this long without a frame the devices read as disconnected and the headset as off.
const double LINK_TIMEOUT_SECONDS = 1.0;

// ---- The display: own 90 Hz clock, no window (a virtual display, as wireless drivers use) ----

const double HZ = 90.0;
const uint32_t EYE_W = 2016, EYE_H = 2240;

class Display : public vr::IVRDisplayComponent, public vr::IVRVirtualDisplay
{
public:
	Clock::time_point start = Clock::now();
	std::atomic< uint64_t > presents{ 0 };

	uint64_t vsync_count() const
	{
		double s = std::chrono::duration< double >( Clock::now() - start ).count();
		return static_cast< uint64_t >( s * HZ );
	}

	// IVRDisplayComponent
	void GetWindowBounds( int32_t *x, int32_t *y, uint32_t *w, uint32_t *h ) override
	{
		*x = 0;
		*y = 0;
		*w = EYE_W * 2;
		*h = EYE_H;
	}
	bool IsDisplayOnDesktop() override { return false; }
	bool IsDisplayRealDisplay() override { return false; }
	void GetRecommendedRenderTargetSize( uint32_t *w, uint32_t *h ) override
	{
		*w = EYE_W;
		*h = EYE_H;
	}
	void GetEyeOutputViewport( vr::EVREye eye, uint32_t *x, uint32_t *y, uint32_t *w, uint32_t *h ) override
	{
		*x = eye == vr::Eye_Left ? 0 : EYE_W;
		*y = 0;
		*w = EYE_W;
		*h = EYE_H;
	}
	// About 100 degrees each way; tangents of the half angles, top negative as OpenVR wants.
	void GetProjectionRaw( vr::EVREye, float *l, float *r, float *t, float *b ) override
	{
		*l = -1.19f;
		*r = 1.19f;
		*t = -1.19f;
		*b = 1.19f;
	}
	// No lens: the image is shown as rendered.
	vr::DistortionCoordinates_t ComputeDistortion( vr::EVREye, float u, float v ) override
	{
		vr::DistortionCoordinates_t d;
		d.rfRed[ 0 ] = d.rfGreen[ 0 ] = d.rfBlue[ 0 ] = u;
		d.rfRed[ 1 ] = d.rfGreen[ 1 ] = d.rfBlue[ 1 ] = v;
		return d;
	}
	bool ComputeInverseDistortion( vr::HmdVector2_t *, vr::EVREye, uint32_t, float, float ) override { return false; }

	// IVRVirtualDisplay. The compositor hands over each finished image; it is not looked at
	// (the game's own frame report is the measurement), only counted.
	void Present( const vr::PresentInfo_t *, uint32_t ) override { presents.fetch_add( 1, std::memory_order_relaxed ); }
	// Paces the compositor at HZ: returns at the next tick of the clock.
	void WaitForPresent() override
	{
		auto next = start + std::chrono::duration_cast< Clock::duration >(
								std::chrono::duration< double >( static_cast< double >( vsync_count() + 1 ) / HZ ) );
		std::this_thread::sleep_until( next );
	}
	bool GetTimeSinceLastVsync( float *since, uint64_t *count ) override
	{
		double s = std::chrono::duration< double >( Clock::now() - start ).count();
		uint64_t n = static_cast< uint64_t >( s * HZ );
		*since = static_cast< float >( s - static_cast< double >( n ) / HZ );
		*count = n;
		return true;
	}
};

// ---- Devices ----

vr::DriverPose_t driver_pose( const Pose &now, const Pose &before, double dt, bool connected )
{
	vr::DriverPose_t p = {};
	p.qWorldFromDriverRotation.w = 1.0;
	p.qDriverFromHeadRotation.w = 1.0;
	p.deviceIsConnected = connected;
	p.poseIsValid = connected && now.tracked;
	p.result = p.poseIsValid ? vr::TrackingResult_Running_OK : vr::TrackingResult_Running_OutOfRange;
	for ( int i = 0; i < 3; i++ )
	{
		p.vecPosition[ i ] = now.p[ i ];
		// Velocity from the last two frames, so SteamVR's prediction and a game's throw see
		// the motion the script meant.
		if ( dt > 0.0 && before.tracked && now.tracked )
			p.vecVelocity[ i ] = ( now.p[ i ] - before.p[ i ] ) / dt;
	}
	p.qRotation.x = now.q[ 0 ];
	p.qRotation.y = now.q[ 1 ];
	p.qRotation.z = now.q[ 2 ];
	p.qRotation.w = now.q[ 3 ];
	if ( p.qRotation.x == 0 && p.qRotation.y == 0 && p.qRotation.z == 0 && p.qRotation.w == 0 )
		p.qRotation.w = 1.0;
	return p;
}

class Headset : public vr::ITrackedDeviceServerDriver
{
public:
	uint32_t index = vr::k_unTrackedDeviceIndexInvalid;
	vr::VRInputComponentHandle_t proximity = vr::k_ulInvalidInputComponentHandle;
	vr::DriverPose_t pose = {};
	Display display;

	vr::EVRInitError Activate( uint32_t id ) override
	{
		index = id;
		auto c = vr::VRProperties()->TrackedDeviceToPropertyContainer( id );
		auto *p = vr::VRProperties();
		p->SetStringProperty( c, vr::Prop_ModelNumber_String, "Sproutyard stand-in headset" );
		p->SetStringProperty( c, vr::Prop_ManufacturerName_String, "Sproutyard" );
		p->SetStringProperty( c, vr::Prop_TrackingSystemName_String, "sproutyard_standin" );
		p->SetFloatProperty( c, vr::Prop_DisplayFrequency_Float, static_cast< float >( HZ ) );
		p->SetFloatProperty( c, vr::Prop_UserIpdMeters_Float, 0.064f );
		p->SetFloatProperty( c, vr::Prop_UserHeadToEyeDepthMeters_Float, 0.0f );
		p->SetFloatProperty( c, vr::Prop_SecondsFromVsyncToPhotons_Float, 0.011f );
		p->SetBoolProperty( c, vr::Prop_IsOnDesktop_Bool, false );
		p->SetBoolProperty( c, vr::Prop_ContainsProximitySensor_Bool, true );
		p->SetStringProperty( c, vr::Prop_InputProfilePath_String, "{sproutyard_standin}/input/standin_hmd_profile.json" );
		vr::VRDriverInput()->CreateBooleanComponent( c, "/proximity", &proximity );
		return vr::VRInitError_None;
	}
	void Deactivate() override { index = vr::k_unTrackedDeviceIndexInvalid; }
	void EnterStandby() override {}
	void *GetComponent( const char *name ) override
	{
		if ( strcmp( name, vr::IVRDisplayComponent_Version ) == 0 )
			return static_cast< vr::IVRDisplayComponent * >( &display );
		if ( strcmp( name, vr::IVRVirtualDisplay_Version ) == 0 )
			return static_cast< vr::IVRVirtualDisplay * >( &display );
		return nullptr;
	}
	void DebugRequest( const char *, char *out, uint32_t n ) override
	{
		if ( n > 0 )
			out[ 0 ] = 0;
	}
	vr::DriverPose_t GetPose() override { return pose; }
};

enum Input
{
	TriggerValue,
	TriggerClick,
	TriggerTouch,
	GripValue,
	GripForce,
	GripTouch,
	StickX,
	StickY,
	StickClick,
	StickTouch,
	AClick,
	ATouch,
	BClick,
	BTouch,
	SystemClick,
	SystemTouch,
	InputCount
};

class Controller : public vr::ITrackedDeviceServerDriver
{
public:
	explicit Controller( int hand ) : hand( hand ) {}
	const int hand; // 0 left, 1 right
	uint32_t index = vr::k_unTrackedDeviceIndexInvalid;
	vr::PropertyContainerHandle_t container = vr::k_ulInvalidPropertyContainer;
	vr::VRInputComponentHandle_t in[ InputCount ] = {};
	vr::VRInputComponentHandle_t haptic = vr::k_ulInvalidInputComponentHandle;
	vr::DriverPose_t pose = {};

	vr::EVRInitError Activate( uint32_t id ) override
	{
		index = id;
		container = vr::VRProperties()->TrackedDeviceToPropertyContainer( id );
		auto c = container;
		auto *p = vr::VRProperties();
		auto *i = vr::VRDriverInput();
		// Shown to SteamVR as an Index controller, so a game's bindings for
		// /interaction_profiles/valve/index_controller apply with no binding file of our own.
		p->SetStringProperty( c, vr::Prop_ModelNumber_String, "Sproutyard stand-in controller" );
		p->SetStringProperty( c, vr::Prop_ManufacturerName_String, "Sproutyard" );
		p->SetStringProperty( c, vr::Prop_TrackingSystemName_String, "sproutyard_standin" );
		p->SetStringProperty( c, vr::Prop_ControllerType_String, "knuckles" );
		p->SetStringProperty( c, vr::Prop_InputProfilePath_String, "{indexcontroller}/input/index_controller_profile.json" );
		p->SetStringProperty( c, vr::Prop_RenderModelName_String,
			hand == 0 ? "{indexcontroller}valve_controller_knu_1_0_left" : "{indexcontroller}valve_controller_knu_1_0_right" );
		p->SetInt32Property( c, vr::Prop_ControllerRoleHint_Int32,
			hand == 0 ? vr::TrackedControllerRole_LeftHand : vr::TrackedControllerRole_RightHand );
		p->SetInt32Property( c, vr::Prop_DeviceClass_Int32, vr::TrackedDeviceClass_Controller );
		const auto one = vr::VRScalarUnits_NormalizedOneSided, two = vr::VRScalarUnits_NormalizedTwoSided;
		i->CreateScalarComponent( c, "/input/trigger/value", &in[ TriggerValue ], vr::VRScalarType_Absolute, one );
		i->CreateBooleanComponent( c, "/input/trigger/click", &in[ TriggerClick ] );
		i->CreateBooleanComponent( c, "/input/trigger/touch", &in[ TriggerTouch ] );
		i->CreateScalarComponent( c, "/input/grip/value", &in[ GripValue ], vr::VRScalarType_Absolute, one );
		i->CreateScalarComponent( c, "/input/grip/force", &in[ GripForce ], vr::VRScalarType_Absolute, one );
		i->CreateBooleanComponent( c, "/input/grip/touch", &in[ GripTouch ] );
		i->CreateScalarComponent( c, "/input/thumbstick/x", &in[ StickX ], vr::VRScalarType_Absolute, two );
		i->CreateScalarComponent( c, "/input/thumbstick/y", &in[ StickY ], vr::VRScalarType_Absolute, two );
		i->CreateBooleanComponent( c, "/input/thumbstick/click", &in[ StickClick ] );
		i->CreateBooleanComponent( c, "/input/thumbstick/touch", &in[ StickTouch ] );
		i->CreateBooleanComponent( c, "/input/a/click", &in[ AClick ] );
		i->CreateBooleanComponent( c, "/input/a/touch", &in[ ATouch ] );
		i->CreateBooleanComponent( c, "/input/b/click", &in[ BClick ] );
		i->CreateBooleanComponent( c, "/input/b/touch", &in[ BTouch ] );
		i->CreateBooleanComponent( c, "/input/system/click", &in[ SystemClick ] );
		i->CreateBooleanComponent( c, "/input/system/touch", &in[ SystemTouch ] );
		i->CreateHapticComponent( c, "/output/haptic", &haptic );
		return vr::VRInitError_None;
	}
	void Deactivate() override { index = vr::k_unTrackedDeviceIndexInvalid; }
	void EnterStandby() override {}
	void *GetComponent( const char * ) override { return nullptr; }
	void DebugRequest( const char *, char *out, uint32_t n ) override
	{
		if ( n > 0 )
			out[ 0 ] = 0;
	}
	vr::DriverPose_t GetPose() override { return pose; }

	void update_inputs( const Controls &c )
	{
		auto *i = vr::VRDriverInput();
		const bool stick = c.sx != 0.0f || c.sy != 0.0f;
		i->UpdateScalarComponent( in[ TriggerValue ], c.trigger, 0 );
		i->UpdateBooleanComponent( in[ TriggerClick ], c.trigger >= 0.9f, 0 );
		i->UpdateBooleanComponent( in[ TriggerTouch ], c.trigger > 0.05f, 0 );
		i->UpdateScalarComponent( in[ GripValue ], c.squeeze, 0 );
		// The engine binds an Index grip to its force (decision 0912), so force follows the
		// scripted squeeze too; one number cannot tell finger curl and pressure apart.
		i->UpdateScalarComponent( in[ GripForce ], c.squeeze, 0 );
		i->UpdateBooleanComponent( in[ GripTouch ], c.squeeze > 0.05f, 0 );
		i->UpdateScalarComponent( in[ StickX ], c.sx, 0 );
		i->UpdateScalarComponent( in[ StickY ], c.sy, 0 );
		i->UpdateBooleanComponent( in[ StickClick ], ( c.buttons & 1 ) != 0, 0 );
		i->UpdateBooleanComponent( in[ StickTouch ], stick || ( c.buttons & 1 ) != 0, 0 );
		i->UpdateBooleanComponent( in[ AClick ], ( c.buttons & 2 ) != 0, 0 );
		i->UpdateBooleanComponent( in[ ATouch ], ( c.buttons & 2 ) != 0, 0 );
		i->UpdateBooleanComponent( in[ BClick ], ( c.buttons & 4 ) != 0, 0 );
		i->UpdateBooleanComponent( in[ BTouch ], ( c.buttons & 4 ) != 0, 0 );
		i->UpdateBooleanComponent( in[ SystemClick ], ( c.buttons & 8 ) != 0, 0 );
		i->UpdateBooleanComponent( in[ SystemTouch ], ( c.buttons & 8 ) != 0, 0 );
	}
};

// ---- The provider SteamVR loads ----

class Provider : public vr::IServerTrackedDeviceProvider
{
public:
	vr::EVRInitError Init( vr::IVRDriverContext *ctx ) override
	{
		VR_INIT_SERVER_DRIVER_CONTEXT( ctx );
		std::string why;
		uint16_t port = fresh_marker_port( &why );
		if ( port == 0 )
		{
			log( ( "off: " + why ).c_str() );
			VR_CLEANUP_SERVER_DRIVER_CONTEXT();
			return vr::VRInitError_Init_HmdNotFound;
		}
		if ( !udp.open( port, 100 ) )
		{
			log( "off: cannot bind 127.0.0.1 port from the marker" );
			VR_CLEANUP_SERVER_DRIVER_CONTEXT();
			return vr::VRInitError_Init_HmdNotFound;
		}
		running = true;
		reader = std::thread( &Provider::read_loop, this );
		log( "on: stand-in headset and two controllers" );
		auto *host = vr::VRServerDriverHost();
		host->TrackedDeviceAdded( "SYSI-HMD-0001", vr::TrackedDeviceClass_HMD, &headset );
		host->TrackedDeviceAdded( "SYSI-CTL-LEFT", vr::TrackedDeviceClass_Controller, &hands[ 0 ] );
		host->TrackedDeviceAdded( "SYSI-CTL-RIGHT", vr::TrackedDeviceClass_Controller, &hands[ 1 ] );
		return vr::VRInitError_None;
	}

	void Cleanup() override
	{
		if ( running )
		{
			running = false;
			if ( reader.joinable() )
				reader.join(); // returns within the 100 ms receive timeout
			udp.close();
		}
		VR_CLEANUP_SERVER_DRIVER_CONTEXT();
	}

	const char *const *GetInterfaceVersions() override { return vr::k_InterfaceVersions; }

	// Called by vrserver every frame: copies the newest frame out under the lock, then talks
	// to SteamVR with no lock held.
	void RunFrame() override
	{
		Frame now, before;
		double dt, age;
		bool have;
		{
			std::lock_guard< std::mutex > g( link.m );
			now = link.latest;
			before = link.previous;
			have = link.have;
			dt = std::chrono::duration< double >( link.latest_at - link.previous_at ).count();
			age = std::chrono::duration< double >( Clock::now() - link.latest_at ).count();
		}
		const bool live = have && age < LINK_TIMEOUT_SECONDS;
		auto *host = vr::VRServerDriverHost();
		headset.pose = driver_pose( now.head, before.head, dt, live );
		if ( headset.index != vr::k_unTrackedDeviceIndexInvalid )
		{
			host->TrackedDevicePoseUpdated( headset.index, headset.pose, sizeof( vr::DriverPose_t ) );
			vr::VRDriverInput()->UpdateBooleanComponent( headset.proximity, live && now.worn, 0 );
		}
		for ( int h = 0; h < 2; h++ )
		{
			Controller &c = hands[ h ];
			c.pose = driver_pose( now.hand[ h ], before.hand[ h ], dt, live );
			if ( c.index == vr::k_unTrackedDeviceIndexInvalid )
				continue;
			host->TrackedDevicePoseUpdated( c.index, c.pose, sizeof( vr::DriverPose_t ) );
			c.update_inputs( live ? now.ctl[ h ] : Controls{} );
		}
		vr::VREvent_t ev;
		while ( host->PollNextEvent( &ev, sizeof ev ) )
		{
			if ( ev.eventType != vr::VREvent_Input_HapticVibration )
				continue;
			// VREvent_t is packed (4-byte on Linux), so its 8-byte fields may be misaligned:
			// copy the bytes out rather than bind a reference (UBSan caught this).
			vr::VREvent_HapticVibration_t hv;
			memcpy( &hv, reinterpret_cast< const char * >( &ev ) + offsetof( vr::VREvent_t, data ), sizeof hv );
			for ( int h = 0; h < 2; h++ )
				if ( hv.containerHandle == hands[ h ].container )
					send_haptic( h, hv.fDurationSeconds, hv.fFrequency, hv.fAmplitude );
		}
		if ( Clock::now() - last_status > std::chrono::milliseconds( 100 ) )
		{
			send_status();
			last_status = Clock::now();
		}
	}

	bool ShouldBlockStandbyMode() override { return false; }
	void EnterStandby() override {}
	void LeaveStandby() override {}

private:
	Udp udp;
	std::thread reader;
	std::atomic< bool > running{ false };
	Link link;
	Headset headset;
	Controller hands[ 2 ] = { Controller( 0 ), Controller( 1 ) };
	Clock::time_point last_status;

	static void log( const char *msg )
	{
		if ( auto *l = vr::VRDriverLog() )
		{
			std::string s = std::string( "sproutyard_standin: " ) + msg + "\n";
			l->Log( s.c_str() );
		}
	}

	void read_loop()
	{
		uint8_t buf[ 256 ];
		while ( running )
		{
			sockaddr_in from;
			int n = udp.recv( buf, sizeof buf, &from );
			if ( n < 0 )
				continue; // timeout: look at `running` again
			Frame f;
			bool ok = decode_frame( buf, static_cast< size_t >( n ), &f );
			std::lock_guard< std::mutex > g( link.m );
			if ( !ok )
			{
				link.dropped++;
				continue;
			}
			link.previous = link.latest;
			link.previous_at = link.latest_at;
			link.latest = f;
			link.latest_at = Clock::now();
			if ( !link.have )
			{
				link.previous = f;
				link.previous_at = link.latest_at;
			}
			link.have = true;
			link.peer = from;
			link.have_peer = true;
			link.frames++;
		}
	}

	bool peer( sockaddr_in *to, Frame *last, uint32_t *frames, uint32_t *dropped )
	{
		std::lock_guard< std::mutex > g( link.m );
		*to = link.peer;
		*last = link.latest;
		*frames = link.frames;
		*dropped = link.dropped;
		return link.have_peer;
	}

	void send_status()
	{
		sockaddr_in to;
		Frame last;
		uint32_t frames, dropped;
		if ( !peer( &to, &last, &frames, &dropped ) )
			return;
		uint8_t b[ STATUS_BYTES ] = {};
		put_header( b, KIND_STATUS );
		uint64_t vsyncs = headset.display.vsync_count();
		uint64_t presents = headset.display.presents.load( std::memory_order_relaxed );
		uint32_t devices = ( headset.index != vr::k_unTrackedDeviceIndexInvalid ? 1u : 0u ) |
			( hands[ 0 ].index != vr::k_unTrackedDeviceIndexInvalid ? 2u : 0u ) |
			( hands[ 1 ].index != vr::k_unTrackedDeviceIndexInvalid ? 4u : 0u );
		memcpy( b + 8, &frames, 4 );
		memcpy( b + 12, &last.seq, 4 );
		memcpy( b + 16, &vsyncs, 8 );
		memcpy( b + 24, &presents, 8 );
		memcpy( b + 32, &devices, 4 );
		memcpy( b + 36, &dropped, 4 );
		udp.send( b, sizeof b, to );
	}

	void send_haptic( int hand, float seconds, float frequency, float amplitude )
	{
		sockaddr_in to;
		Frame last;
		uint32_t frames, dropped;
		if ( !peer( &to, &last, &frames, &dropped ) )
			return;
		uint8_t b[ HAPTIC_BYTES ] = {};
		put_header( b, KIND_HAPTIC );
		uint32_t h = static_cast< uint32_t >( hand );
		memcpy( b + 8, &h, 4 );
		memcpy( b + 12, &seconds, 4 );
		memcpy( b + 16, &frequency, 4 );
		memcpy( b + 20, &amplitude, 4 );
		udp.send( b, sizeof b, to );
	}
};

Provider g_provider;

} // namespace

STANDIN_EXPORT void *HmdDriverFactory( const char *name, int *ret )
{
	if ( strcmp( name, vr::IServerTrackedDeviceProvider_Version ) == 0 )
		return &g_provider;
	if ( ret )
		*ret = vr::VRInitError_Init_InterfaceNotFound;
	return nullptr;
}
