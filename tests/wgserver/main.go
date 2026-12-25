// A WireGuard server for the tests, built on wireguard-go. It needs no admin rights: the network
// behind it exists only inside this process, so a page from it can only have come through the tunnel.
//
//	http://lean.vpn/           a page that reports its size, printed here as "PAGE 1280x720"
//	http://lean.vpn/ip         the address the visitor comes from
//	http://lean.vpn/bytes?n=N  N bytes
//	http://lean.vpn/upload     answers with the number of bytes received
package main

import (
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"flag"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"net/netip"
	"os"
	"strconv"

	"golang.org/x/crypto/curve25519"
	"golang.org/x/net/dns/dnsmessage"
	"golang.zx2c4.com/wireguard/conn"
	"golang.zx2c4.com/wireguard/device"
	"golang.zx2c4.com/wireguard/tun/netstack"
)

const page = `<!doctype html><meta name="viewport" content="width=device-width">
<title>Through the tunnel</title><h1>Through the tunnel</h1>
<script>
setInterval(() => fetch("/report?size=" + innerWidth + "x" + innerHeight), 500)
</script>`

var serverIP = netip.MustParseAddr("10.9.0.1")

// Fixed keys, so that the server can be restarted. They protect nothing.
func keys(name string) (private, public []byte) {
	seed := sha256.Sum256([]byte("lean browser test " + name))
	public, err := curve25519.X25519(seed[:], curve25519.Basepoint)
	check(err)
	return seed[:], public
}

func main() {
	port := flag.Int("port", 51820, "UDP port")
	host := flag.String("host", "127.0.0.1", "address of this machine as the client sees it")
	conf := flag.String("conf", "", "write the client's config to this file")
	flag.Parse()

	serverPrivate, serverPublic := keys("server")
	clientPrivate, clientPublic := keys("client")
	shared, _ := keys("shared")
	b64 := base64.StdEncoding.EncodeToString
	if *conf != "" {
		check(os.WriteFile(*conf, []byte(fmt.Sprintf(`[Interface]
PrivateKey = %s
Address = 10.9.0.2/32
DNS = %s

[Peer]
PublicKey = %s
PresharedKey = %s
AllowedIPs = 10.9.0.0/16
Endpoint = %s
`, b64(clientPrivate), serverIP, b64(serverPublic), b64(shared),
			net.JoinHostPort(*host, strconv.Itoa(*port)))), 0o600))
	}

	tun, network, err := netstack.CreateNetTUN([]netip.Addr{serverIP}, nil, 1420)
	check(err)
	dev := device.NewDevice(tun, conn.NewDefaultBind(), device.NewLogger(device.LogLevelError, ""))
	check(dev.IpcSet(fmt.Sprintf(
		"private_key=%s\nlisten_port=%d\npublic_key=%s\npreshared_key=%s\nallowed_ip=10.9.0.2/32\n",
		hex.EncodeToString(serverPrivate), *port, hex.EncodeToString(clientPublic),
		hex.EncodeToString(shared))))
	check(dev.Up())

	dns, err := network.ListenUDP(&net.UDPAddr{Port: 53})
	check(err)
	go serveDNS(dns)

	http.HandleFunc("/", func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "text/html")
		io.WriteString(w, page)
	})
	http.HandleFunc("/report", func(_ http.ResponseWriter, r *http.Request) {
		fmt.Println("PAGE", r.FormValue("size"))
	})
	http.HandleFunc("/ip", func(w http.ResponseWriter, r *http.Request) {
		host, _, _ := net.SplitHostPort(r.RemoteAddr)
		io.WriteString(w, host)
	})
	http.HandleFunc("/bytes", func(w http.ResponseWriter, r *http.Request) {
		n, _ := strconv.Atoi(r.FormValue("n"))
		w.Header().Set("Content-Length", strconv.Itoa(n))
		block := make([]byte, 64*1024)
		for i := range block {
			block[i] = byte(i % 251)
		}
		for ; n > 0; n -= len(block) {
			if _, err := w.Write(block[:min(n, len(block))]); err != nil {
				return
			}
		}
	})
	http.HandleFunc("/upload", func(w http.ResponseWriter, r *http.Request) {
		n, _ := io.Copy(io.Discard, r.Body)
		fmt.Fprint(w, n)
	})
	listener, err := network.ListenTCP(&net.TCPAddr{Port: 80})
	check(err)
	fmt.Println("READY")
	check(http.Serve(listener, nil))
}

// Knows one name, lean.vpn.
func serveDNS(conn net.PacketConn) {
	buffer := make([]byte, 1500)
	for {
		n, from, err := conn.ReadFrom(buffer)
		if err != nil {
			return
		}
		var message dnsmessage.Message
		if message.Unpack(buffer[:n]) != nil || len(message.Questions) != 1 {
			continue
		}
		question := message.Questions[0]
		message.Header.Response = true
		message.Header.RecursionAvailable = true
		message.Additionals = nil
		if question.Name.String() != "lean.vpn." {
			message.Header.RCode = dnsmessage.RCodeNameError
		} else if question.Type == dnsmessage.TypeA {
			message.Answers = []dnsmessage.Resource{{
				Header: dnsmessage.ResourceHeader{
					Name: question.Name, Type: question.Type, Class: question.Class, TTL: 60,
				},
				Body: &dnsmessage.AResource{A: serverIP.As4()},
			}}
		}
		if reply, err := message.Pack(); err == nil {
			conn.WriteTo(reply, from)
		}
	}
}

func check(err error) {
	if err != nil {
		log.Fatal(err)
	}
}
