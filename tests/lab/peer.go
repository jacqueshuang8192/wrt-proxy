// Standalone test fixture for an isolated LAN. Replies with the inbound method
// and requested destination. No request is ever relayed to an external host.
package main

import (
	"bufio"
	"encoding/base64"
	"encoding/binary"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"strings"
	"time"
)

func read(r io.Reader, n int) []byte {
	b := make([]byte, n)
	if _, err := io.ReadFull(r, b); err != nil {
		panic(err)
	}
	return b
}
func recoverConn(c net.Conn) {
	if err := recover(); err != nil {
		fmt.Println("closed:", err)
	}
	c.Close()
}
func reply(c net.Conn, r *bufio.Reader, marker string) {
	req, e := http.ReadRequest(r)
	if e != nil {
		return
	}
	fmt.Printf("%s %s\n", marker, req.URL.Path)
	fmt.Fprintf(c, "HTTP/1.1 200 OK\r\nContent-Length: %d\r\nConnection: close\r\n\r\n%s", len(marker), marker)
}
func parseAddr(r io.Reader, t byte) string {
	var host string
	switch t {
	case 1:
		host = net.IP(read(r, 4)).String()
	case 4:
		host = net.IP(read(r, 16)).String()
	case 3:
		host = string(read(r, int(read(r, 1)[0])))
	default:
		panic("bad address type")
	}
	return net.JoinHostPort(host, fmt.Sprint(binary.BigEndian.Uint16(read(r, 2))))
}

func serve(c net.Conn, port int) {
	defer recoverConn(c)
	c.SetDeadline(time.Now().Add(20 * time.Second))
	r := bufio.NewReader(c)
	if port == 8080 {
		reply(c, r, "DIRECT")
		return
	}
	if port == 3128 || port == 3129 {
		req, err := http.ReadRequest(r)
		if err != nil || req.Method != "CONNECT" {
			return
		}
		if port == 3129 && req.Header.Get("Proxy-Authorization") != "Basic "+base64.StdEncoding.EncodeToString([]byte("demo:t@#st-中文")) {
			fmt.Fprint(c, "HTTP/1.1 407 Authentication required\r\n\r\n")
			return
		}
		fmt.Println("HTTP CONNECT", req.Host)
		fmt.Fprint(c, "HTTP/1.1 200 Connection established\r\n\r\n")
		reply(c, r, "HTTP "+req.Host)
		return
	}
	b := read(r, 2)
	if b[0] != 5 {
		return
	}
	read(r, int(b[1]))
	if port == 1081 {
		c.Write([]byte{5, 2})
		h := read(r, 2)
		u := string(read(r, int(h[1])))
		p := string(read(r, int(read(r, 1)[0])))
		if u != "demo" || p != "t@#st-中文" {
			c.Write([]byte{1, 1})
			return
		}
		c.Write([]byte{1, 0})
	} else {
		c.Write([]byte{5, 0})
	}
	h := read(r, 4)
	host := parseAddr(r, h[3])
	if h[1] == 3 {
		// The fixture has a single fixed UDP relay port.
		c.Write([]byte{5, 0, 0, 1, 198, 51, 100, 2, 0x04, 0x3a})
		io.Copy(io.Discard, r)
		return
	}
	if h[1] != 1 {
		return
	}
	fmt.Println("SOCKS5 CONNECT", host)
	c.Write([]byte{5, 0, 0, 1, 0, 0, 0, 0, 0, 0})
	reply(c, r, "SOCKS5 "+host)
}

func udpServer(host string, port int) {
	c, e := net.ListenPacket("udp", fmt.Sprintf("%s:%d", host, port))
	if e != nil {
		panic(e)
	}
	buf := make([]byte, 65535)
	for {
		n, addr, err := c.ReadFrom(buf)
		if err != nil {
			return
		}
		msg := []byte("DIRECT-UDP")
		if port == 1082 {
			if n < 10 {
				continue
			}
			size := 10
			if buf[3] == 4 {
				size = 22
			} else if buf[3] == 3 {
				size = int(buf[4]) + 7
			}
			if size > n {
				continue
			}
			msg = append(buf[:size], []byte("SOCKS5-UDP")...)
		}
		c.WriteTo(msg, addr)
	}
}

func main() {
	// Bind the reply source explicitly when the test peer has a second
	// address. The extra address only exists inside the offline VM segment.
	if len(os.Args) == 2 && os.Args[1] == "echo-cn" {
		udpServer("223.5.5.5", 4243)
		return
	}
	if len(os.Args) > 2 {
		target := os.Args[2]
		if os.Args[1] == "udp" {
			c, err := net.DialTimeout("udp", target, 2*time.Second)
			if err != nil {
				panic(err)
			}
			defer c.Close()
			c.SetDeadline(time.Now().Add(2 * time.Second))
			c.Write([]byte("check"))
			b := make([]byte, 256)
			n, e := c.Read(b)
			if e != nil {
				fmt.Println("BLOCKED")
				return
			}
			fmt.Println(string(b[:n]))
			return
		}
		client := http.Client{Timeout: 3 * time.Second}
		resp, e := client.Get("http://" + target + "/check")
		if e != nil {
			fmt.Println("ERROR", e)
			os.Exit(1)
		}
		defer resp.Body.Close()
		b, _ := io.ReadAll(io.LimitReader(resp.Body, 512))
		fmt.Println(strings.TrimSpace(string(b)))
		return
	}
	for _, port := range []int{1082, 4242, 443} {
		go udpServer("", port)
	}
	for _, port := range []int{8080, 1080, 1081, 3128, 3129} {
		ln, err := net.Listen("tcp", fmt.Sprintf(":%d", port))
		if err != nil {
			panic(err)
		}
		go func(l net.Listener, p int) {
			for {
				c, e := l.Accept()
				if e != nil {
					return
				}
				go serve(c, p)
			}
		}(ln, port)
	}
	select {}
}
