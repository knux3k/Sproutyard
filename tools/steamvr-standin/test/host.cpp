// A fake vrserver for testing the stand-in driver without SteamVR (decision 0910). It loads
// the built driver library the way SteamVR does (HmdDriverFactory, Init with a driver context,
// TrackedDeviceAdded then Activate, RunFrame in a loop, a compositor thread calling the
// virtual display), records what the driver tells it and prints that as JSON.
//
//   standin_host <driver library> off
//       Init must refuse (no fresh marker) and add no devices. Exit 0 when it does.
//   standin_host <driver library> on <seconds>
//       Init must accept; runs for <seconds>, asks the right controller for one haptic pulse
//       at 0.5 s, then prints what it saw.
//
// Test code: plain C++ with fixed-size records, single process, no attempt at SteamVR's full
// behaviour beyond what the driver calls.

#include <openvr_driver.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <map>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#ifdef _WIN32
#include <windows.h>
#else
#include <dlfcn.h>
#endif

using Clock = std::chrono::steady_clock;

namespace
{

std::mutex g_m; // guards everything recorded below (driver calls come from two threads here)

struct Device
{
	std::string serial;
	vr::ETrackedDeviceClass cls;
	vr::ITrackedDeviceServerDriver *driver;
	vr::DriverPose_t pose = {};
	uint32_t pose_updates = 0;
};
std::vector< Device > g_devices;
std::map< std::pair< uint64_t, int >, std::string > g_props; // (container, prop) -> value
struct Component
{
	uint64_t container;
	std::string name;
	double value = 0;
	uint32_t updates = 0;
};
std::vector< Component > g_components; // handle = index + 1
std::vector< std::string > g_log;
std::vector< vr::VREvent_t > g_events;

class Settings : public vr::IVRSettings
{
public:
	const char *GetSettingsErrorNameFromEnum( vr::EVRSettingsError ) override { return "none"; }
	void SetBool( const char *, const char *, bool, vr::EVRSettingsError *e ) override { ok( e ); }
	void SetInt32( const char *, const char *, int32_t, vr::EVRSettingsError *e ) override { ok( e ); }
	void SetFloat( const char *, const char *, float, vr::EVRSettingsError *e ) override { ok( e ); }
	void SetString( const char *, const char *, const char *, vr::EVRSettingsError *e ) override { ok( e ); }
	bool GetBool( const char *, const char *, vr::EVRSettingsError *e ) override { return missing( e ), false; }
	int32_t GetInt32( const char *, const char *, vr::EVRSettingsError *e ) override { return missing( e ), 0; }
	float GetFloat( const char *, const char *, vr::EVRSettingsError *e ) override { return missing( e ), 0.0f; }
	void GetString( const char *, const char *, char *v, uint32_t n, vr::EVRSettingsError *e ) override
	{
		if ( n )
			v[ 0 ] = 0;
		missing( e );
	}
	void RemoveSection( const char *, vr::EVRSettingsError *e ) override { ok( e ); }
	void RemoveKeyInSection( const char *, const char *, vr::EVRSettingsError *e ) override { ok( e ); }

private:
	static void ok( vr::EVRSettingsError *e )
	{
		if ( e )
			*e = vr::VRSettingsError_None;
	}
	static void missing( vr::EVRSettingsError *e )
	{
		if ( e )
			*e = vr::VRSettingsError_UnsetSettingHasNoDefault;
	}
};

class Properties : public vr::IVRProperties
{
public:
	vr::ETrackedPropertyError ReadPropertyBatch( vr::PropertyContainerHandle_t, vr::PropertyRead_t *b, uint32_t n ) override
	{
		for ( uint32_t i = 0; i < n; i++ )
			b[ i ].eError = vr::TrackedProp_UnknownProperty;
		return vr::TrackedProp_Success;
	}
	vr::ETrackedPropertyError WritePropertyBatch( vr::PropertyContainerHandle_t c, vr::PropertyWrite_t *b, uint32_t n ) override
	{
		std::lock_guard< std::mutex > g( g_m );
		for ( uint32_t i = 0; i < n; i++ )
		{
			const vr::PropertyWrite_t &w = b[ i ];
			char v[ 512 ] = {};
			if ( w.unTag == vr::k_unStringPropertyTag )
				snprintf( v, sizeof v, "%.*s", static_cast< int >( w.unBufferSize ), static_cast< const char * >( w.pvBuffer ) );
			else if ( w.unTag == vr::k_unFloatPropertyTag )
				snprintf( v, sizeof v, "%g", static_cast< double >( *static_cast< const float * >( w.pvBuffer ) ) );
			else if ( w.unTag == vr::k_unBoolPropertyTag )
				snprintf( v, sizeof v, "%s", *static_cast< const bool * >( w.pvBuffer ) ? "true" : "false" );
			else if ( w.unTag == vr::k_unInt32PropertyTag )
				snprintf( v, sizeof v, "%d", *static_cast< const int32_t * >( w.pvBuffer ) );
			else
				snprintf( v, sizeof v, "(tag %u)", w.unTag );
			// Strings are stored with their terminator; drop it for the record.
			std::string s( v );
			g_props[ { c, static_cast< int >( w.prop ) } ] = s;
			b[ i ].eError = vr::TrackedProp_Success;
			b[ i ].eSetError = vr::TrackedProp_Success;
		}
		return vr::TrackedProp_Success;
	}
	const char *GetPropErrorNameFromEnum( vr::ETrackedPropertyError ) override { return "error"; }
	vr::PropertyContainerHandle_t TrackedDeviceToPropertyContainer( vr::TrackedDeviceIndex_t d ) override { return 100 + d; }
};

class DriverLog : public vr::IVRDriverLog
{
public:
	void Log( const char *m ) override
	{
		std::lock_guard< std::mutex > g( g_m );
		std::string s( m );
		while ( !s.empty() && ( s.back() == '\n' || s.back() == '\r' ) )
			s.pop_back();
		g_log.push_back( s );
	}
};

class Input : public vr::IVRDriverInput
{
public:
	vr::EVRInputError add( vr::PropertyContainerHandle_t c, const char *name, vr::VRInputComponentHandle_t *h )
	{
		std::lock_guard< std::mutex > g( g_m );
		g_components.push_back( { c, name } );
		*h = g_components.size();
		return vr::VRInputError_None;
	}
	vr::EVRInputError set( vr::VRInputComponentHandle_t h, double v )
	{
		std::lock_guard< std::mutex > g( g_m );
		if ( h == 0 || h > g_components.size() )
			return vr::VRInputError_InvalidHandle;
		g_components[ h - 1 ].value = v;
		g_components[ h - 1 ].updates++;
		return vr::VRInputError_None;
	}
	vr::EVRInputError CreateBooleanComponent( vr::PropertyContainerHandle_t c, const char *n, vr::VRInputComponentHandle_t *h ) override { return add( c, n, h ); }
	vr::EVRInputError UpdateBooleanComponent( vr::VRInputComponentHandle_t h, bool v, double ) override { return set( h, v ? 1.0 : 0.0 ); }
	vr::EVRInputError CreateScalarComponent( vr::PropertyContainerHandle_t c, const char *n, vr::VRInputComponentHandle_t *h, vr::EVRScalarType, vr::EVRScalarUnits ) override { return add( c, n, h ); }
	vr::EVRInputError UpdateScalarComponent( vr::VRInputComponentHandle_t h, float v, double ) override { return set( h, v ); }
	vr::EVRInputError CreateHapticComponent( vr::PropertyContainerHandle_t c, const char *n, vr::VRInputComponentHandle_t *h ) override { return add( c, n, h ); }
	vr::EVRInputError CreateSkeletonComponent( vr::PropertyContainerHandle_t, const char *, const char *, const char *, vr::EVRSkeletalTrackingLevel, const vr::VRBoneTransform_t *, uint32_t, vr::VRInputComponentHandle_t * ) override { return vr::VRInputError_InvalidHandle; }
	vr::EVRInputError UpdateSkeletonComponent( vr::VRInputComponentHandle_t, vr::EVRSkeletalMotionRange, const vr::VRBoneTransform_t *, uint32_t ) override { return vr::VRInputError_InvalidHandle; }
	vr::EVRInputError CreatePoseComponent( vr::PropertyContainerHandle_t, const char *, vr::VRInputComponentHandle_t * ) override { return vr::VRInputError_InvalidHandle; }
	vr::EVRInputError UpdatePoseComponent( vr::VRInputComponentHandle_t, const vr::HmdMatrix34_t *, double ) override { return vr::VRInputError_InvalidHandle; }
	vr::EVRInputError CreateEyeTrackingComponent( vr::PropertyContainerHandle_t, const char *, vr::VRInputComponentHandle_t * ) override { return vr::VRInputError_InvalidHandle; }
	vr::EVRInputError UpdateEyeTrackingComponent( vr::VRInputComponentHandle_t, const vr::VREyeTrackingData_t *, double ) override { return vr::VRInputError_InvalidHandle; }
};

class Host : public vr::IVRServerDriverHost
{
public:
	bool TrackedDeviceAdded( const char *serial, vr::ETrackedDeviceClass cls, vr::ITrackedDeviceServerDriver *d ) override
	{
		uint32_t index;
		{
			std::lock_guard< std::mutex > g( g_m );
			index = static_cast< uint32_t >( g_devices.size() );
			g_devices.push_back( { serial, cls, d } );
		}
		// vrserver activates a device after it is added (here at once, on the same thread).
		return d->Activate( index ) == vr::VRInitError_None;
	}
	void TrackedDevicePoseUpdated( uint32_t i, const vr::DriverPose_t &p, uint32_t size ) override
	{
		std::lock_guard< std::mutex > g( g_m );
		if ( i < g_devices.size() && size == sizeof( vr::DriverPose_t ) )
		{
			g_devices[ i ].pose = p;
			g_devices[ i ].pose_updates++;
		}
	}
	void VsyncEvent( double ) override {}
	void VendorSpecificEvent( uint32_t, vr::EVREventType, const vr::VREvent_Data_t &, double ) override {}
	bool IsExiting() override { return false; }
	bool PollNextEvent( vr::VREvent_t *e, uint32_t size ) override
	{
		std::lock_guard< std::mutex > g( g_m );
		if ( g_events.empty() || size != sizeof( vr::VREvent_t ) )
			return false;
		*e = g_events.front();
		g_events.erase( g_events.begin() );
		return true;
	}
	void GetRawTrackedDevicePoses( float, vr::TrackedDevicePose_t *, uint32_t ) override {}
	void RequestRestart( const char *, const char *, const char *, const char * ) override {}
	uint32_t GetFrameTimings( vr::Compositor_FrameTiming *, uint32_t ) override { return 0; }
	void SetDisplayEyeToHead( uint32_t, const vr::HmdMatrix34_t &, const vr::HmdMatrix34_t & ) override {}
	void SetDisplayProjectionRaw( uint32_t, const vr::HmdRect2_t &, const vr::HmdRect2_t & ) override {}
	void SetRecommendedRenderTargetSize( uint32_t, uint32_t, uint32_t ) override {}
};

class Manager : public vr::IVRDriverManager
{
public:
	uint32_t GetDriverCount() const override { return 1; }
	uint32_t GetDriverName( vr::DriverId_t, char *v, uint32_t n ) override
	{
		snprintf( v, n, "sproutyard_standin" );
		return 19;
	}
	vr::DriverHandle_t GetDriverHandle( const char * ) override { return 1; }
	bool IsEnabled( vr::DriverId_t ) const override { return true; }
};

class Resources : public vr::IVRResources
{
public:
	uint32_t LoadSharedResource( const char *, char *, uint32_t ) override { return 0; }
	uint32_t GetResourceFullPath( const char *, const char *, char *v, uint32_t n ) override
	{
		if ( n )
			v[ 0 ] = 0;
		return 0;
	}
};

Settings g_settings;
Properties g_properties;
DriverLog g_logger;
Input g_input;
Host g_host;
Manager g_manager;
Resources g_resources;

class Context : public vr::IVRDriverContext
{
public:
	void *GetGenericInterface( const char *v, vr::EVRInitError *e ) override
	{
		if ( e )
			*e = vr::VRInitError_None;
		if ( !strcmp( v, vr::IVRSettings_Version ) )
			return &g_settings;
		if ( !strcmp( v, vr::IVRProperties_Version ) )
			return &g_properties;
		if ( !strcmp( v, vr::IVRDriverLog_Version ) )
			return &g_logger;
		if ( !strcmp( v, vr::IVRDriverInput_Version ) )
			return &g_input;
		if ( !strcmp( v, vr::IVRServerDriverHost_Version ) )
			return &g_host;
		if ( !strcmp( v, vr::IVRDriverManager_Version ) )
			return &g_manager;
		if ( !strcmp( v, vr::IVRResources_Version ) )
			return &g_resources;
		if ( e )
			*e = vr::VRInitError_Init_InterfaceNotFound;
		return nullptr;
	}
	vr::DriverHandle_t GetDriverHandle() override { return 1; }
};
Context g_context;

typedef void *( *Factory )( const char *, int * );

Factory load( const char *path )
{
#ifdef _WIN32
	HMODULE m = LoadLibraryA( path );
	return m ? reinterpret_cast< Factory >( GetProcAddress( m, "HmdDriverFactory" ) ) : nullptr;
#else
	void *m = dlopen( path, RTLD_NOW | RTLD_LOCAL );
	if ( !m )
		fprintf( stderr, "dlopen: %s\n", dlerror() );
	return m ? reinterpret_cast< Factory >( dlsym( m, "HmdDriverFactory" ) ) : nullptr;
#endif
}

std::string json_str( const std::string &s )
{
	std::string o = "\"";
	for ( char c : s )
	{
		if ( c == '"' || c == '\\' )
			o += '\\';
		if ( static_cast< unsigned char >( c ) >= 0x20 )
			o += c;
	}
	return o + "\"";
}

const char *class_name( vr::ETrackedDeviceClass c )
{
	return c == vr::TrackedDeviceClass_HMD ? "hmd" : c == vr::TrackedDeviceClass_Controller ? "controller" : "other";
}

} // namespace

int main( int argc, char **argv )
{
	if ( argc < 3 )
	{
		fprintf( stderr, "usage: standin_host <driver library> off | on <seconds>\n" );
		return 2;
	}
	Factory factory = load( argv[ 1 ] );
	if ( !factory )
	{
		fprintf( stderr, "cannot load HmdDriverFactory from %s\n", argv[ 1 ] );
		return 2;
	}
	int err = 0;
	auto *provider = static_cast< vr::IServerTrackedDeviceProvider * >( factory( vr::IServerTrackedDeviceProvider_Version, &err ) );
	if ( !provider )
	{
		fprintf( stderr, "factory refused the provider interface\n" );
		return 2;
	}
	const bool on = strcmp( argv[ 2 ], "on" ) == 0;
	vr::EVRInitError init = provider->Init( &g_context );
	if ( !on )
	{
		bool refused = init == vr::VRInitError_Init_HmdNotFound && g_devices.empty();
		printf( "{\"mode\":\"off\",\"init\":%d,\"devices\":%zu,\"log\":%s}\n", static_cast< int >( init ), g_devices.size(),
			json_str( g_log.empty() ? "" : g_log.back() ).c_str() );
		return refused ? 0 : 1;
	}
	if ( init != vr::VRInitError_None )
	{
		printf( "{\"mode\":\"on\",\"init\":%d,\"log\":%s}\n", static_cast< int >( init ), json_str( g_log.empty() ? "" : g_log.back() ).c_str() );
		return 1;
	}
	const double seconds = argc > 3 ? atof( argv[ 3 ] ) : 2.0;

	// The compositor: present then wait, as SteamVR does with a virtual display.
	auto *display = static_cast< vr::IVRVirtualDisplay * >( g_devices.at( 0 ).driver->GetComponent( vr::IVRVirtualDisplay_Version ) );
	auto *panel = static_cast< vr::IVRDisplayComponent * >( g_devices.at( 0 ).driver->GetComponent( vr::IVRDisplayComponent_Version ) );
	std::atomic< bool > run{ true };
	std::vector< double > intervals;
	std::thread compositor( [ & ] {
		Clock::time_point last = Clock::now();
		uint64_t id = 0;
		while ( run )
		{
			vr::PresentInfo_t info = {};
			info.nFrameId = ++id;
			display->Present( &info, sizeof info );
			display->WaitForPresent();
			Clock::time_point now = Clock::now();
			intervals.push_back( std::chrono::duration< double, std::milli >( now - last ).count() );
			last = now;
		}
	} );

	const Clock::time_point start = Clock::now();
	bool buzzed = false;
	uint32_t run_frames = 0;
	while ( std::chrono::duration< double >( Clock::now() - start ).count() < seconds )
	{
		if ( !buzzed && std::chrono::duration< double >( Clock::now() - start ).count() > 0.5 && g_devices.size() == 3 )
		{
			vr::VREvent_t e = {};
			e.eventType = vr::VREvent_Input_HapticVibration;
			e.data.hapticVibration.containerHandle = 100 + 2; // the right controller's container
			e.data.hapticVibration.fDurationSeconds = 0.1f;
			e.data.hapticVibration.fFrequency = 160.0f;
			e.data.hapticVibration.fAmplitude = 0.75f;
			std::lock_guard< std::mutex > g( g_m );
			g_events.push_back( e );
			buzzed = true;
		}
		provider->RunFrame();
		run_frames++;
		std::this_thread::sleep_for( std::chrono::milliseconds( 4 ) );
	}
	run = false;
	compositor.join();
	provider->Cleanup();

	// Report.
	std::lock_guard< std::mutex > g( g_m );
	std::vector< double > iv( intervals.begin() + ( intervals.size() > 5 ? 5 : 0 ), intervals.end() );
	std::sort( iv.begin(), iv.end() );
	double p50 = iv.empty() ? 0 : iv[ iv.size() / 2 ], p99 = iv.empty() ? 0 : iv[ ( iv.size() * 99 ) / 100 ];
	uint32_t w = 0, h = 0;
	panel->GetRecommendedRenderTargetSize( &w, &h );
	printf( "{\"mode\":\"on\",\"init\":0,\"run_frames\":%u,\"eye\":[%u,%u],\"on_desktop\":%s,", run_frames, w, h, panel->IsDisplayOnDesktop() ? "true" : "false" );
	printf( "\"present_interval_ms\":{\"p50\":%.3f,\"p99\":%.3f,\"count\":%zu},\"devices\":[", p50, p99, iv.size() );
	for ( size_t i = 0; i < g_devices.size(); i++ )
	{
		const Device &d = g_devices[ i ];
		const vr::DriverPose_t &p = d.pose;
		printf( "%s{\"serial\":%s,\"class\":\"%s\",\"connected\":%s,\"valid\":%s,\"position\":[%.4f,%.4f,%.4f],"
				"\"rotation\":[%.4f,%.4f,%.4f,%.4f],\"velocity\":[%.4f,%.4f,%.4f],\"pose_updates\":%u,\"props\":{",
			i ? "," : "", json_str( d.serial ).c_str(), class_name( d.cls ), p.deviceIsConnected ? "true" : "false",
			p.poseIsValid ? "true" : "false", p.vecPosition[ 0 ], p.vecPosition[ 1 ], p.vecPosition[ 2 ], p.qRotation.x,
			p.qRotation.y, p.qRotation.z, p.qRotation.w, p.vecVelocity[ 0 ], p.vecVelocity[ 1 ], p.vecVelocity[ 2 ], d.pose_updates );
		bool first = true;
		for ( const auto &kv : g_props )
			if ( kv.first.first == 100 + i )
			{
				printf( "%s\"%d\":%s", first ? "" : ",", kv.first.second, json_str( kv.second ).c_str() );
				first = false;
			}
		printf( "},\"inputs\":{" );
		first = true;
		for ( const Component &c : g_components )
			if ( c.container == 100 + i )
			{
				printf( "%s%s:%g", first ? "" : ",", json_str( c.name ).c_str(), c.value );
				first = false;
			}
		printf( "}}" );
	}
	printf( "],\"log\":[" );
	for ( size_t i = 0; i < g_log.size(); i++ )
		printf( "%s%s", i ? "," : "", json_str( g_log[ i ] ).c_str() );
	printf( "]}\n" );
	return 0;
}
