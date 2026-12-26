#!/bin/sh
# Run on the Mac. Only SSH is needed on the router. No password is recorded.
set -eu
base=$(CDPATH='' cd "$(dirname "$0")" && pwd)
dist=$base/dist
[ -f "$dist/SHA256SUMS" ] || dist=$base
fail() { printf '安装未完成，%s\n' "$*" >&2; exit 1; }
[ -f "$dist/SHA256SUMS" ] || fail '请先解压整个安装包，保留 dist 目录。'
host=${1:-}
port=${2:-22}
if [ -z "$host" ]; then
	printf '请输入 ZWRT 管理地址（例如 192.168.1.1，不带 http://）\n> '
	read -r host
	printf '请输入 SSH 端口，直接回车使用 22\n> '
	read -r port
	port=${port:-22}
fi
host=${host#root@}
case "$host" in ''|-*|*[!a-zA-Z0-9.:_-]*) fail '管理地址格式不正确。';; esac
case "$port" in ''|*[!0-9]*) fail '端口应为数字。';; esac
if ! [ "$port" -gt 0 ] || ! [ "$port" -le 65535 ]; then
	fail '端口范围为 1 到 65535。'
fi
tmp=$(mktemp -d /tmp/pp-install.XXXXXXXX)
sock="$tmp/ssh"
remote() {
	ssh -o ConnectTimeout=10 -o ControlMaster=auto -o ControlPersist=40s \
		-o ControlPath="$sock" -T -p "$port" "root@$host" "$@"
}
cleanup() {
	ssh -S "$sock" -O exit -p "$port" "root@$host" >/dev/null 2>&1 || :
	rm -f "$sock"
	rmdir "$tmp" 2>/dev/null || :
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
printf '将连接 root@%s，检查系统、空间和 Mihomo。\n' "$host"
# Everything inside this quoted heredoc is executed on the router.
probe_router() {
remote 'sh -s' <<'CHECK'
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
[ "$(id -u)" = 0 ] || { echo '需要路由器 root 权限。' >&2; exit 1; }
for cmd in ubus nft jsonfilter ip sha256sum fw4; do
	command -v "$cmd" >/dev/null || { echo "缺少 $cmd，请检查固件依赖。" >&2; exit 1; }
done
command -v curl >/dev/null || echo '订阅拉取和出口检测建议安装 curl 与 ca-bundle。' >&2
[ -d /www/luci-static/resources ] || { echo '请先安装 LuCI。' >&2; exit 1; }
if command -v apk >/dev/null; then kind=apk
elif command -v opkg >/dev/null; then kind=ipk
else echo '未找到 apk 或 opkg。' >&2; exit 1; fi
arch=$(uname -m)
case "$arch" in
	aarch64|arm64) ;;
	*) echo '当前安装包内的 Rust 后端适用于 ARM64。' >&2; exit 1 ;;
esac
variant=arm64
for f in /usr/lib/phoneproxy/mihomo /usr/bin/mihomo /usr/sbin/mihomo \
		/etc/openclash/core/clash_meta /etc/mihomo/mihomo; do
	if [ -f "$f" ] && [ -x "$f" ] && "$f" -v 2>/dev/null | grep -qi mihomo; then
		variant=lite
		echo "已找到 $f，将复用此内核文件。" >&2
		break
	fi
done
flash=$(df -k /usr/lib | awk 'END {print $(NF-2)}')
ram=$(df -k /tmp | awk 'END {print $(NF-2)}')
mem=$(awk '/^MemAvailable:/ {print $2}' /proc/meminfo)
echo "架构 $arch，包格式 $kind，闪存可用 ${flash} KiB，内存可用 ${mem} KiB。" >&2
if [ "$variant" = arm64 ]; then
	# Leave room for the compressed core, the Rust program and LuCI.
	[ "$flash" -ge 40960 ] || { echo '含地理数据的完整版建议至少留出 40 MiB 闪存。可先安装外置 Mihomo，再使用精简版。' >&2; exit 1; }
	if [ ! -x /var/run/phoneproxy/mihomo ]; then
		[ "$ram" -ge 65536 ] && [ "$mem" -ge 98304 ] ||
			{ echo '内存盘建议可用 64 MiB，系统可用内存建议至少 96 MiB。请释放空间或复用已安装的 Mihomo。' >&2; exit 1; }
	fi
	[ "$ram" -ge 30720 ] || { echo '上传完整版需要约 30 MiB 临时空间。' >&2; exit 1; }
else
	[ "$flash" -ge 16384 ] || { echo '含地理数据的精简版建议至少留出 16 MiB 闪存。' >&2; exit 1; }
fi
printf '%s/%s\n' "$variant" "$kind"
CHECK
}
probe=$(probe_router) || fail '无法通过安装前检查。请核对管理地址、SSH 和上述提示。'
case "$probe" in
	arm64/apk|lite/apk) kind=apk ;;
	arm64/ipk|lite/ipk) kind=ipk ;;
	*) fail '系统返回了无法识别的包类型。' ;;
esac
file=$(awk -v dir="${probe%/*}/" -v ext=".$kind" 'index($2,dir)==1 && substr($2,length($2)-3)==ext {print $2}' "$dist/SHA256SUMS")
case "$file" in ''|*..*|*[!a-zA-Z0-9_./-]*) fail '安装清单缺失或包含多个同类文件。';; esac
signed=0
if [ "$kind" = apk ]; then
	version=${file##*/luci-app-phoneproxy-}
	candidate="luci-app-phoneproxy-${probe%/*}-signed-$version"
	if [ -f "$dist/signed/$candidate" ]; then
		dist=$dist/signed
		file=$candidate
		signed=1
		printf '找到同版本签名包，将使用路由器已信任的公钥验签。\n'
	fi
fi
hash=$(awk -v f="$file" '$2==f {print $1}' "$dist/SHA256SUMS")
case "$hash" in ''|*[!a-f0-9]*) fail '校验文件无效。';; esac
[ "${#hash}" -eq 64 ] || fail 'SHA-256 长度异常。'
[ -f "$dist/$file" ] || fail "找不到 $file，请解压完整安装包。"
if command -v shasum >/dev/null; then
	actual=$(shasum -a 256 "$dist/$file" | awk '{print $1}')
else
	actual=$(sha256sum "$dist/$file" | awk '{print $1}')
fi
[ "$actual" = "$hash" ] || fail '本地安装包校验不通过。'
printf '正在上传并安装 %s\n' "$file"
# The only substituted values are a fixed package format and a hex digest.
# shellcheck disable=SC2016
remote "set -eu; kind=$kind; signed=$signed; expected=$hash;"'
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
umask 077
work=$(mktemp -d /tmp/phoneproxy-install.XXXXXXXX)
pkg="$work/phoneproxy.$kind"
cleanup_pkg() { rm -f "$pkg"; rmdir "$work" 2>/dev/null || :; }
trap cleanup_pkg EXIT
trap "exit 1" HUP INT TERM
cat > "$pkg"
echo "$expected  $pkg" | sha256sum -c - || exit 1
if [ "$kind" = apk ]; then
	if [ "$signed" = 1 ]; then
		apk verify "$pkg"
		apk --no-network --repositories-file /dev/null add "$pkg"
	else
		apk --no-network --repositories-file /dev/null add --allow-untrusted "$pkg"
	fi
else
	opkg install "$pkg"
fi
cleanup_pkg
i=0
until ubus call phoneproxy get 2>/dev/null | jsonfilter -e "@.config.enabled" 2>/dev/null | grep -Eq "^(true|false)$"; do
	i=$((i+1))
	[ "$i" -lt 6 ] || { echo "请检查 /etc/init.d/rpcd 和 phoneproxy 服务。" >&2; exit 1; }
	sleep 1
done
' <"$dist/$file" || fail '上传或安装未成功，请查看上面的错误信息。'
printf '安装成功。请刷新 LuCI，打开「服务 → 手机代理」。首次安装默认停用。\n'
