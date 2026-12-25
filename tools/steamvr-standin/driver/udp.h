// A loopback UDP socket for the stand-in driver: Windows (Winsock) and POSIX behind one small
// struct, so standin.cpp has no #ifdefs. Only 127.0.0.1 is ever bound or sent to.
#pragma once
#include <cstddef>
#include <cstdint>

#ifdef _WIN32
#include <winsock2.h>
#include <ws2tcpip.h>
typedef SOCKET udp_fd;
static const udp_fd udp_none = INVALID_SOCKET;
#else
#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>
typedef int udp_fd;
static const udp_fd udp_none = -1;
#endif

struct Udp
{
	udp_fd fd = udp_none;

	// Binds 127.0.0.1:port; receives wait at most timeout_ms so the reader thread can stop.
	bool open( uint16_t port, int timeout_ms )
	{
#ifdef _WIN32
		WSADATA wsa;
		if ( WSAStartup( MAKEWORD( 2, 2 ), &wsa ) != 0 )
			return false;
#endif
		fd = socket( AF_INET, SOCK_DGRAM, IPPROTO_UDP );
		if ( fd == udp_none )
			return false;
		sockaddr_in a = {};
		a.sin_family = AF_INET;
		a.sin_port = htons( port );
		a.sin_addr.s_addr = htonl( INADDR_LOOPBACK );
		if ( bind( fd, reinterpret_cast< sockaddr * >( &a ), sizeof a ) != 0 )
		{
			close();
			return false;
		}
#ifdef _WIN32
		DWORD t = static_cast< DWORD >( timeout_ms );
		setsockopt( fd, SOL_SOCKET, SO_RCVTIMEO, reinterpret_cast< const char * >( &t ), sizeof t );
#else
		timeval t = { timeout_ms / 1000, ( timeout_ms % 1000 ) * 1000 };
		setsockopt( fd, SOL_SOCKET, SO_RCVTIMEO, &t, sizeof t );
#endif
		return true;
	}

	// Bytes received (0..cap), or -1 on timeout or error. `from` is the sender.
	int recv( uint8_t *buf, size_t cap, sockaddr_in *from )
	{
		socklen_t len = sizeof *from;
		int n = static_cast< int >( recvfrom( fd, reinterpret_cast< char * >( buf ), static_cast< int >( cap ), 0,
			reinterpret_cast< sockaddr * >( from ), &len ) );
		return n;
	}

	void send( const uint8_t *buf, size_t n, const sockaddr_in &to )
	{
		sendto( fd, reinterpret_cast< const char * >( buf ), static_cast< int >( n ), 0,
			reinterpret_cast< const sockaddr * >( &to ), sizeof to );
	}

	void close()
	{
		if ( fd == udp_none )
			return;
#ifdef _WIN32
		closesocket( fd );
		WSACleanup();
#else
		::close( fd );
#endif
		fd = udp_none;
	}
};
