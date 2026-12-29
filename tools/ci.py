#!/usr/bin/env python3
"""Create APK/IPK packages, then install and exercise them on disposable OpenWrt guests."""
import argparse
import concurrent.futures
import contextlib
import gzip
import hashlib
import json
import os
from pathlib import Path
import shlex
import shutil
import socket
import subprocess as sp
import tempfile
import time
from types import SimpleNamespace

import build

ROOT = build.BASE
DIST = ROOT / 'dist'
FIRMWARE = {
    '25': ('25.12.7', '10380bc7e628ab16c5a946894b42739d8ed00eebdb41b963776e14e689ece711',
           'fcdb805b1679f9cfaa7924e81ddb50a20d534da76ca8723e26bd670e09ee7277'),
    '24': ('24.10.8', 'ccc97f1598224e73a5f75fb1612c284db037f02fa050d1a18b5b2ee93631e37e',
           '1d829b6087d561f9e278679a5525ae4fdd68716d8d2a4e1525500b247d99aada')
}
ALPINE = 'https://dl-cdn.alpinelinux.org/alpine/v3.23/releases/aarch64/alpine-minirootfs-3.23.0-aarch64.tar.gz'
ALPINE_SHA = '5552106ac866be0c46fdff7a2991a1ed85c0464301a1ac87454c41739d5b6431'
CORE = f'https://github.com/MetaCubeX/mihomo/releases/download/v{build.CORE_VERSION}/mihomo-linux-arm64-v{build.CORE_VERSION}.gz'


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def fetch(path, url, digest):
    if not path.is_file() or sha(path) != digest:
        print('Fetching', url, flush=True)
        tmp = path.with_suffix('.partial')
        sp.run(['curl', '-fsSL', '--proto', '=https', '--proto-redir', '=https',
                '--connect-timeout', '20', '--max-time', '300', '--retry', '3',
                '-o', tmp, url], check=True)
        if sha(tmp) != digest:
            tmp.unlink()
            raise RuntimeError(f'Invalid SHA-256 from {url}')
        tmp.replace(path)
    print('Verified', path.name, flush=True)


def inputs(cache):
    jobs = [(cache/'alpine.tar.gz', ALPINE, ALPINE_SHA), (cache/'mihomo.gz', CORE, build.CORE_HASH)]
    for filename, (_, digest) in build.GEO_FILES.items():
        url = f'https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/{build.GEO_REVISION}/{filename}'
        jobs.append((cache / filename, url, digest))
    for series, (ver, kernel_hash, fs_hash) in FIRMWARE.items():
        base = f'https://downloads.openwrt.org/releases/{ver}/targets/armsr/armv8/openwrt-{ver}-armsr-armv8-'
        for name, digest in [('generic-kernel.bin', kernel_hash), ('generic-ext4-rootfs.img.gz', fs_hash)]:
            jobs.append((cache/f'{series}-{name}', base+name, digest))
    cache.mkdir(exist_ok=True, parents=True)
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        for job in [pool.submit(fetch, *j) for j in jobs]:
            job.result()


class Guest:
    """An isolated ARM64 router. Only the loopback SSH forward is exposed."""

    def __init__(self, port, work):
        self.ssh = ['ssh', '-F', '/dev/null', '-q', '-T', '-p', str(port),
                    '-o', 'BatchMode=yes', '-o', 'IdentitiesOnly=yes', '-o', 'ConnectTimeout=5',
                    '-o', 'StrictHostKeyChecking=accept-new', '-o', f'UserKnownHostsFile={work}/known',
                    '-i', str(work/'id'), 'root@127.0.0.1']

    def run(self, command, data=b'', timeout=100):
        result = sp.run([*self.ssh, command], input=data, stdout=sp.PIPE, timeout=timeout)
        if result.returncode:
            print(result.stdout[:2000].decode('utf-8', errors='replace'), flush=True)
            raise RuntimeError(f'Guest command failed ({result.returncode}): {command}')
        return result.stdout

    def prepare(self, archive):
        # OpenWrt ships a reduced apk. Use the full, pinned apk-tools inside
        # its own Alpine directory. Nothing is installed on the host.
        self.run('mkdir -p /tmp/apkroot; tar xzf - -C /tmp/apkroot; '
                 'chroot /tmp/apkroot /sbin/apk --version', archive.read_bytes())

    def mkpkg(self, directory, args):
        # APK stores the owning user/group by name. Build as root in the
        # disposable VM to avoid encoding CI runner identities in the package.
        tar = sp.check_output(['tar', '-cf', '-', 'files', 'scripts'], cwd=directory,
                              env={**os.environ,'COPYFILE_DISABLE':'1'})
        cmd = ('set -e; cd /tmp/apkroot; rm -rf files scripts package.apk; '
               'tar xf -; chown -R 0:0 files scripts; '
               'chroot /tmp/apkroot /sbin/apk ' + shlex.join(args) +
               ' >&2; cat package.apk')
        (directory/'package.apk').write_bytes(self.run(cmd,tar))

    def info(self):
        return json.loads(self.run('ubus -t 35 call phoneproxy get'))

    def test(self, package, full, kind):
        print('Install and test', package.relative_to(DIST), flush=True)
        apk = 'apk --no-network --repositories-file /dev/null'
        if kind == 'apk':
            install = f'{apk} add --allow-untrusted'
            remove = f'{apk} del {build.PACKAGE}'
        else:
            install,remove = 'opkg install', f'opkg remove {build.PACKAGE}'
        remote = '/tmp/' + build.download_name(package.relative_to(DIST))
        self.run(f'set -e; cat >{remote}; echo "{sha(package)}  {remote}" | sha256sum -c -; '
                 f'{install} {remote}; rm -f {remote}; sleep 1; '
                 'test -x /usr/libexec/rpcd/phoneproxy; test -x /etc/init.d/phoneproxy; '
                 'test -s /www/luci-static/resources/phoneproxy/importer.wasm; '
                 'test ! -e /usr/share/phoneproxy/engine; ubus call phoneproxy devices >/dev/null',
                 package.read_bytes())
        # Compare installed assets with the checkout. This catches stale JS,
        # missing subdirectories, bad permissions and packaging the wrong tree.
        paths = [p for p in sorted((ROOT/'root').rglob('*')) if p.is_file() and not p.name.startswith('.')]
        checks = ''.join(f'{sha(p)}  /{p.relative_to(ROOT/"root")}\n' for p in paths)
        for relative, binary in build.BINARIES.items():
            checks += f'{sha(binary)}  /{relative}\n'
        for name, digest in build.GEO_FILES.values():
            checks += f'{digest}  /usr/share/phoneproxy/{name}\n'
        if full:
            checks += f'{build.CORE_HASH}  /usr/lib/phoneproxy/mihomo.gz\n'
        self.run('sha256sum -c -', checks.encode())
        initial = self.info()
        if initial['status'].get('backend') != 'rust' or initial['status'].get('version') != build.UPSTREAM:
            raise RuntimeError('Rust rpcd binary is absent or has the wrong version')
        if (not initial['geo']['ready'] or 'CN' not in initial['geo']['geoip']
                or 'cn' not in initial['geo']['geosite'] or initial['config']['routing']['mode'] != 'global'):
            raise RuntimeError('Invalid bundled GeoIP/GeoSite data or initial strategy')
        if initial['config']['enabled'] or initial['status']['state'] != 'stopped':
            raise RuntimeError('New installs must not proxy any client')
        if initial.get('tailscale') != []:
            raise RuntimeError('No Tailscale identity may be created on install')
        def tail(op, **args):
            return json.loads(self.run('ubus call phoneproxy tailop ' + shlex.quote(
                json.dumps(dict(op=op, **args)))))
        for address in ('192.168.1.1', '127.0.0.1', 'auto:other', '100.100.100.100'):
            if tail('add', name='invalid', exit=address)['ok']:
                raise RuntimeError('Invalid exit address accepted')
        entry = tail('add', name='Offline fixture', exit='100.64.0.2')['node']
        listing = json.loads(self.run('ubus call phoneproxy tailscale'))
        if (len(listing['nodes']) != 1 or listing['nodes'][0]['session']['saved']
                or listing['nodes'][0]['used'] or 'auth-key' in str(listing)):
            raise RuntimeError('Unrequested Tailscale login or incorrect state')
        req = dict(initial['config'], enabled=True, mode='tailscale', primaryId=entry['id'],
                   macs=['02:00:00:00:01:07'])
        reply = json.loads(self.run('ubus call phoneproxy save ' + shlex.quote(
            json.dumps({'config':json.dumps(req)}))))
        if reply.get('ok') is not False or '授权' not in reply.get('error', ''):
            raise RuntimeError('Unapproved Tailscale entry could be activated')
        if not tail('remove', id=entry['id']).get('ok') or self.info()['config'] != initial['config']:
            raise RuntimeError('Independent Tailscale inventory changed default routing')
        if initial['config'].get('profiles') != {} or initial['feeds']:
            raise RuntimeError('New installs must not create profiles or subscriptions')
        empty = json.loads(self.run("ubus call phoneproxy candidates " + shlex.quote(json.dumps({
            'strategy': 'fallback', 'filter': json.dumps({'limit': 2, 'sort': 'score'})}))))
        if not empty.get('ok') or empty.get('ready') is not False or empty['members']:
            raise RuntimeError('Dynamic group did not handle an empty node pool')
        for request, expected in [
            ({'url':'https://127.0.0.1/invalid'}, '内网'),
            ({'url':'http://127.0.0.1:8080/invalid', 'allowHttp':True}, '内网'),
            ({'url':'http://feed.example:11111/invalid'}, '确认'),
        ]:
            denied = json.loads(self.run('ubus call phoneproxy subscribe ' + shlex.quote(json.dumps(request))))
            if (denied.get('ok') is not False or expected not in denied.get('error', '')
                    or 'invalid' in str(denied) or '127.0.0.1' in str(denied)):
                raise RuntimeError('Subscription destination was accepted, reflected or not checked')
        if full:
            # The test interface and address are synthetic. No client traffic
            # is sent to the upstream. All guest networking is restricted.
            cfg = dict(initial['config'], enabled=True, mode='http', protect=True, routing={'mode':'rule'},
                       macs=['02:00:00:00:01:07', '02:00:00:00:01:08', '02:00:00:00:01:09'],
                       profiles={'02:00:00:00:01:08': {'alias': 'Lab', 'routing': {
                           'mode': 'rule', 'items': [{'kind': 'GEOSITE', 'value': 'youtube', 'action': 'reject'}]}},
                                 '02:00:00:00:01:09': {'paused': True}},
                       node={'server':'192.0.2.1','port':3128})
            payload = json.dumps({'config': json.dumps(cfg)})
            reply = json.loads(self.run('ubus -t 35 call phoneproxy save ' + shlex.quote(payload)))
            if not reply.get('ok') or reply['status']['state'] != 'running' or not reply['status']['protected']:
                print(self.run('logread -e phoneproxy | tail -20').decode())
                raise RuntimeError(f'Mihomo or the firewall failed to start: {reply.get("error")}')
            live = json.loads(self.run('cat /var/run/phoneproxy/live/config.yaml'))
            if live['rules'][:3] != ['GEOSITE,cn,DIRECT', 'GEOIP,CN,DIRECT,no-resolve', 'MATCH,PhoneProxy']:
                raise RuntimeError('Wrong mainland policy in isolated guest')
            if live['sub-rules']['device1'][0] != 'GEOSITE,youtube,REJECT':
                raise RuntimeError('Independent device policy compiled incorrectly')
            rules = self.run('nft list table inet phoneproxy')
            if b'pp_tcp_1' not in rules or b'02:00:00:00:01:09' in rules:
                raise RuntimeError('Paused device entered the selector')
            for mac, action in zip(cfg['macs'], ('proxy', 'reject', 'direct')):
                query = dict(target='www.youtube.com', port=443, network='TCP', mac=mac)
                item = json.loads(self.run('ubus -t 30 call phoneproxy match ' + shlex.quote(json.dumps(query))))
                if item.get('action') != action:
                    raise RuntimeError('Unexpected per-device GeoSite result')
            report = json.loads(self.run('ubus -t 35 call phoneproxy diagnose ' + shlex.quote(
                json.dumps({'mac': cfg['macs'][1], 'active': False}))))
            if (not report.get('ok') or report['active']
                    or not any(row.get('counts', {}).get('proxy') == 0 for row in report['items'])):
                raise RuntimeError('Passive diagnosis must distinguish idle state from real replies')
            for target, expected in [('www.baidu.com','GEOSITE,cn'), ('223.5.5.5','GEOIP,CN')]:
                query = json.dumps(dict(target=target,port=443,network='TCP'))
                preview = json.loads(self.run('ubus -t 30 call phoneproxy match ' + shlex.quote(query)))
                if preview.get('action') != 'direct' or preview.get('rule') != expected:
                    raise RuntimeError('Local rule preview disagrees with the bundled policy')
            # A change of outbound with the same LAN topology must not stop the worker.
            pid = self.run('cat /var/run/phoneproxy/pid')
            cfg['revision'] = reply['config']['revision']
            cfg['routing'] = {'mode':'global'}
            payload = json.dumps({'config':json.dumps(cfg)})
            changed = json.loads(self.run('ubus -t 35 call phoneproxy save ' + shlex.quote(payload)))
            if changed.get('applied') != 'hot' or pid != self.run('cat /var/run/phoneproxy/pid'):
                raise RuntimeError('Hot reload failed or unexpectedly changed the core PID')
            usage = json.loads(self.run('ubus call phoneproxy traffic'))
            if (not usage.get('ok') or usage['total']['down'] != 0
                    or '02:00:00:00:01:07' not in usage['devices']):
                raise RuntimeError('Per-device traffic counters did not initialize')
            for method in ['activity','clear']:
                journal = json.loads(self.run('ubus call phoneproxy ' + method))
                if not journal.get('ok') or journal.get('entries') != []:
                    raise RuntimeError('Unexpected response from ' + method)
            # Exercise in-place recovery in this throwaway, isolated guest.
            self.run('set -e; nft list table inet phoneproxy | grep -q "02:00:00:00:01:07"; '
                     'pid=$(cat /var/run/phoneproxy/pid); nft delete table inet phoneproxy; '
                     'i=0; until nft list table inet phoneproxy 2>/dev/null | grep -q "pp_tcp_0"; do '
                     'i=$((i+1)); test "$i" -le 20; sleep 1; done; '
                     'test "$pid" = "$(cat /var/run/phoneproxy/pid)"; '
                     'ubus -t 35 call phoneproxy disable >/dev/null; test ! -e /var/run/phoneproxy/mihomo')
        elif initial['status']['core']:
            raise RuntimeError('Lite build unexpectedly contains a core')
        self.run(f'set -e; {remove}; test ! -e /usr/libexec/rpcd/phoneproxy; '
                 'test ! -e /etc/init.d/phoneproxy; test ! -e /usr/lib/phoneproxy/mihomo.gz; '
                 'nft list table inet fw4 >/dev/null; '
                 'if nft list tables | grep -q phoneproxy; then exit 1; fi')
        print('PASS', package.name, flush=True)


@contextlib.contextmanager
def boot(series, args):
    print('Booting OpenWrt', FIRMWARE[series][0], flush=True)
    with tempfile.TemporaryDirectory(prefix='phoneproxy-') as tmp:
        work = Path(tmp)
        with gzip.open(args.cache/f'{series}-generic-ext4-rootfs.img.gz') as src, (work/'root.img').open('wb') as dst:
            shutil.copyfileobj(src, dst)
        sp.run(['ssh-keygen','-q','-t','ed25519','-N','','-f',work/'id','-C','pp-ci'],check=True)
        with socket.socket() as s:
            s.bind(('127.0.0.1', 0))
            port = s.getsockname()[1]
        guest = Guest(port, work)
        log = work/'serial.log'
        net = ('user,id=lan,restrict=on,net=192.168.1.0/24,host=192.168.1.2,dns=192.168.1.3,'
               f'hostfwd=tcp:127.0.0.1:{port}-192.168.1.1:22')
        command = [args.qemu, '-machine','virt,accel=tcg', '-cpu','cortex-a53', '-smp','2', '-m','512',
                   '-nographic','-monitor','none','-no-reboot','-kernel',args.cache/f'{series}-generic-kernel.bin',
                   '-drive',f'file={work}/root.img,format=raw,if=virtio',
                   '-append','root=/dev/vda rootwait console=ttyAMA0 rw quiet',
                   '-netdev',net,'-device','virtio-net-pci,netdev=lan,mac=52:54:00:ab:01:01,romfile=',
                   '-netdev','user,id=wan,restrict=on',
                   '-device','virtio-net-pci,netdev=wan,mac=52:54:00:ab:01:02,romfile=']
        with log.open('wb') as serial:
            process = sp.Popen(command,stdin=sp.PIPE,stdout=serial,stderr=sp.STDOUT)
            try:
                def wait_console(token):
                    until = time.monotonic()+120
                    while time.monotonic() < until and process.poll() is None:
                        if token in log.read_bytes():
                            return
                        time.sleep(0.25)
                    raise RuntimeError('Console not ready: ' + log.read_text(errors='replace')[-600:])
                wait_console(b'activate this console')
                process.stdin.write(b'\n')
                process.stdin.flush()
                wait_console(b'root@')
                pub = (work/'id.pub').read_text().strip()
                process.stdin.write(f"umask 077; mkdir -p /etc/dropbear; echo '{pub}' >/etc/dropbear/authorized_keys\n".encode())
                process.stdin.flush()
                for _ in range(25):
                    r = sp.run([*guest.ssh,'ubus list network.interface.lan | grep -q network.interface.lan'],
                               stdout=sp.DEVNULL, stderr=sp.DEVNULL,timeout=12)
                    if not r.returncode:
                        break
                    time.sleep(1)
                else:
                    raise RuntimeError('OpenWrt SSH not ready')
                yield guest
            finally:
                if process.poll() is None:
                    with contextlib.suppress(BrokenPipeError, sp.TimeoutExpired):
                        process.stdin.write(b'\nsync; poweroff\n')
                        process.stdin.flush()
                        process.wait(timeout=12)
                    if process.poll() is None:
                        process.kill()
                        process.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--qemu',default='qemu-system-aarch64')
    parser.add_argument('--cache',type=Path,default=ROOT/'.work'/'cache')
    args = parser.parse_args()
    if not shutil.which(args.qemu):
        raise SystemExit('Install qemu-system-arm, or specify --qemu /path/to/qemu-system-aarch64')
    if os.environ.get('GITHUB_REF_TYPE') == 'tag' and os.environ.get('GITHUB_REF_NAME') != 'v' + build.UPSTREAM:
        raise SystemExit('Release tag must match PKG_VERSION in Makefile')
    build.compile_rust()
    inputs(args.cache)
    with boot('25',args) as wrt:
        wrt.prepare(args.cache/'alpine.tar.gz')
        settings = SimpleNamespace(output=DIST,apk=wrt.mkpkg,format='both',core=args.cache/'mihomo.gz',cache=args.cache)
        for full in [False,True]:
            build.build(settings,full)
        manifest = build.checksum(DIST)
        for rel in sorted(manifest,reverse=True):
            if rel.endswith('.apk'):
                wrt.test(DIST/rel,rel.startswith('arm64/'),'apk')
    with boot('24',args) as wrt:
        for rel in sorted(manifest,reverse=True):
            if rel.endswith('.ipk'):
                wrt.test(DIST/rel,rel.startswith('arm64/'),'ipk')
    print('All four installation tests passed.',flush=True)


if __name__ == '__main__':
    main()
