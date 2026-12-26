# 手机代理 · luci-app-phoneproxy 1.4.0

在路由器上选择一台或多台手机，让选中的设备通过同一个 Mihomo 节点上网。其他设备维持原有网络设置。手机不需要安装客户端，也无需手动设置系统代理。

**1.4.0** 新增独立的「分流规则」页。可以选择全局代理或规则代理，图形化编排 GeoSite、GeoIP、域名、网段、端口和协议规则。支持公网 HTTP 和 HTTPS 订阅，包括带自定义端口的 IP 地址。可按设备查看回传、检测出口，手机重连后沿用原选择，私有 MAC 变化时可重新绑定。独立 LuCI 面板采用 Shadcn Admin 风格，支持浅色、深色、手机抽屉导航和 Ctrl / ⌘ + K 搜索。

路由器上的 Rust 原生程序负责设备发现、策略校验、规则生成、配置保存和 Mihomo 进程管理。浏览器里的 Rust WebAssembly 模块处理 YAML、JSON、代理地址和 MAC 地址。LuCI 保留浏览器端 JavaScript 和 CSS，网络转发继续使用 Mihomo。项目构建及路由器运行均不需要 Node.js 或 npm。

[查看 GitHub 构建与下载](https://github.com/jacqueshuang8192/wrt-proxy/actions/workflows/openwrt.yml) · [Rust 后端](crates/phoneproxy/src/main.rs) · [Rust 导入器](crates/importer/src/lib.rs)

![分流规则页，数据来自双终端隔离测试](docs/luci-routing.png)

[运行概览](docs/luci-desktop.png) · [手机端分流规则](docs/luci-routing-mobile.png) · [图形化编辑器](docs/luci-rule-editor.png) · [实际命中日志](docs/luci-routing-log.png)

目标设备为 **中兴 ZTE ZXHN G7615AV5**，目标固件为 **ZWRT 25.12-SNAPSHOT r38569+1267-7e5ef9ddf2**，平台为 `zte/zx279133`。软件已在独立的 ARM64 OpenWrt 25.12.7 和 24.10.8 虚拟机上验证。真机表现会受无线驱动、NPU 和当前节点影响，请以「连接日志」中的实际下行数据及出口检测为准。

## 获取安装包

已经下载 APK 或 IPK 的用户可以直接按下方的「手动安装」操作。使用 GitHub 构建时，请打开 **Actions → Build OpenWrt packages**，选择一次成功运行，从摘要中下载与路由器对应的包。每台路由器只安装一个包。

| 管理器 | ARM64 完整版 | ARM64 已有 Mihomo |
|---|---|---|
| apk，通常为 OpenWrt 25.12 | `luci-app-phoneproxy-arm64-1.4.0-r1.apk` | `luci-app-phoneproxy-lite-1.4.0-r1.apk` |
| opkg，通常为 OpenWrt 24.10 | `luci-app-phoneproxy-arm64_1.4.0-r1_all.ipk` | `luci-app-phoneproxy-lite_1.4.0-r1_all.ipk` |

- ZWRT 可能定制了软件包管理器。先在路由器 SSH 终端执行 `command -v apk || command -v opkg` 和 `uname -m`。显示 apk 和 aarch64 时，可选第一行的 ARM64 完整版。
- [GitHub Actions 配置](.github/workflows/openwrt.yml)和[构建操作说明](docs/GitHub-Actions.md)均随源码提供。若只有源码，先运行工作流生成安装包。Mac 安装脚本需要离线 ZIP 内的 `dist` 目录。
- ARM64 完整版和 ARM64 精简版都包含 Rust 后端及 WebAssembly 模块，只有完整版包含 Mihomo。原有 1.1.x、1.2.x 和 1.3.x 的 JSON 配置可直接沿用，升级后请强制刷新浏览器。为确保安装包对应原机，请以 `uname -m` 返回的 `aarch64` 或 `arm64` 为准。
- 安装后执行 `/usr/libexec/rpcd/phoneproxy --version` 可核对后端版本。`ubus call phoneproxy status` 会显示 `"backend": "rust"` 和 `"version": "1.4.0"`。

## 在 Mac 上安装

1. Mac 连接这台路由器的局域网，确认可以用 SSH 登录路由器的 root 账号。只需要局域网 SSH，无需开放公网管理。
2. 如果下载了 ZIP，先完整解压。双击 **安装手机代理.command**。也可以在终端键入 `sh` 加一个空格，把这个文件拖进终端，然后按回车。
3. 输入 ZWRT 管理地址，例如 `192.168.1.1`，不带协议和路径。SSH 默认端口为 22。首次连接请确认主机指纹，按终端提示输入路由器密码。输入密码时屏幕不会显示字符。
4. 看到安装成功后，刷新 LuCI，进入 **服务 → 手机代理**。若菜单暂未出现，重新登录一次。首次安装默认停用。

脚本从旁边的 `dist` 目录选择安装包，检查路由器架构、LuCI、firewall4、可用空间和已有内核，上传前后核对 SHA-256。若本地 `dist/signed/` 存在同版本的签名包，脚本优先选用，并要求路由器通过 `apk verify`。若签名验证失败，脚本会停止。GitHub 的离线包默认只包含未签名 APK，脚本对该文件单独允许安装。安装不修改软件源、全局签名设置、无线配置、DHCP 或默认路由。有 SSH 密钥时会优先使用系统 SSH 的现有配置。

如果已在工程目录中，也可以运行以下命令。请换成自己的管理地址和 SSH 端口。

```sh
sh ./安装手机代理.command 192.168.1.1 22
```

## 第一次使用

1. **确认路由器是手机的上网网关。** 如果中兴仅作桥接 AP，实际网关在另一台设备上，应在网关处部署。网关需能看到手机本身的源 MAC。
2. 在「设备管理」勾选手机。可按名称、IP、MAC 搜索，或筛选「仅 Wi-Fi」和「已选」。手机未出现时可手动添加当前 Wi-Fi 详情页显示的 MAC 地址。
3. 打开「节点与订阅」，拉取订阅或填入自己的可用代理。安装包不提供代理账号。首次可先「仅保存」，回到「运行概览」点「检测出口」。
4. 在「分流规则」选择代理模式，按需调整「网络设置」后点「保存并启用」。在手机上打开一个新网页，点「设备动态」中的手机查看该设备的日志。已有的应用连接可能仍走原路径。
5. 「还原」撤销本次未保存的修改。「停用代理」同时解除断线保护，保留配置供下次启用。点侧栏底部「返回 LuCI」退出面板。

### 分流规则

全局和规则两种模式都只对所选网桥、已勾选的 MAC 及已接管的公网连接生效。多个选中设备共用同一套规则和节点。未选设备、路由器自身、管理地址和原有局域网例外保持原路径。切换模式不会替换节点或修改系统防火墙配置。

| 模式 | 行为 |
|---|---|
| 全局代理 | 跳过自定义规则，受管连接统一走所选节点。保留已保存的规则供下次切换。首次安装或从没有分流设置的旧版本升级时，默认保持原全局行为。 |
| 规则代理 | 按列表从上到下匹配第一条启用的条件，选择直连、代理节点或拒绝。未命中时可以单独设置默认处理方式。 |

1. 打开「分流规则」，选择「规则代理」。预设顺序为 `GEOSITE,cn,DIRECT`、`GEOIP,CN,DIRECT,no-resolve`，最后未命中走所选节点。
2. 点击「添加规则」。GeoSite 可按域名分类搜索，例如 `google`、`github`。GeoIP 可按国家、地区或分类代码搜索，例如 `CN`、`JP`、`US`。也可以选择完整域名、域名后缀、关键词、IPv4 / IPv6 网段、目标端口、TCP 或 UDP。输入网段时请用网络地址和前缀长度。
3. 新规则加到顶部。使用上下箭头调整优先级，开关临时停用，铅笔编辑，垃圾桶删除。最多 64 条，重复的已启用条件会被拒绝。点击「恢复大陆直连」并确认可重置草稿。点击「保存并应用」后才会影响流量。
4. 页面显示内核自本次启动以来的命中次数，包含内核自身处理的连接。「连接日志」可按出口筛选，查看具体设备的直连、代理、拒绝或待确认结果和实际回传量。`MATCH` 表示默认出口。命中次数不等于成功次数。
5. 「网络设置」里的 UDP 处理优先。设为阻止或直连时，普通公网 UDP 不进入规则匹配。需按规则处理 UDP 时，请选择通过节点转发并使用支持 UDP 的节点和系统内核。断线保护不禁止运行中明确设为直连的分流规则。

**域名识别与 DNS** 使用已接管的 DNS 记录及 HTTP Host、TLS / QUIC 握手的域名信息匹配，保留原目标地址，不解密 HTTPS。加密客户端问候、应用自带 DNS、非标准端口等可能导致无法识别域名，此时继续按目标 IP 及后续规则匹配。IP 类规则使用已知地址，不额外解析域名。

启用代理 DNS、规则代理且存在已启用的 `GEOSITE,cn` 直连规则时，可勾选「大陆域名使用本地 DNS」。此时 cn 分类通过系统 DNS 解析，其他公网域名仍使用代理 DNS。这个选项控制域名解析，实际连接仍按规则顺序匹配。沿用原有 DNS 时不接管解析。

安装包内置 [MetaCubeX 地理数据库](https://github.com/MetaCubeX/meta-rules-dat/tree/401afc32425fd96507007ce5ec3fd440a4566535) 的 2026-12-26 快照，含 1,574 个 GeoSite 分类和 261 个 GeoIP 分类。完整、精简版均可离线加载，随包升级更新。地理归属由数据版本决定，分类可能存在误差。参见 [Mihomo 匹配规则](https://wiki.metacubex.one/config/rules/)和[数据来源](packaging/GEO-NOTICE)。

### 断开 Wi-Fi 后重新连接

- 手机继续使用相同的 MAC 且接入同一网桥时，已保存的选择持续生效。重新分配 IPv4 地址或使用不同 IPv6 地址均无需重新勾选。设备离线不会自动删除绑定。DHCP 租约和邻居表只能辅助判断在线情况。
- 若手机轮换了私有 MAC，请先核对手机上显示的新地址，在「设备管理 → 已选」找到旧地址，点击「重新绑定」，选择新设备或手动输入地址，确认替换并保存。修改只作用于这条选择，旧地址从名单中移除。为避免错绑，插件不会根据同名或相同 IP 自动迁移。可在手机端将此 Wi-Fi 的私有地址设置为固定。
- 运行中约每 10 秒检查一次插件自己的防火墙表及所需的 UDP 策略路由。丢失的表按原配置重建，冲突时报告异常，保留其他服务的规则。此过程无需打开页面。重建期间不保证已有连接连续或全程阻断直连。换到访客网桥、切换实际网关或手机改走移动数据时，原规则无法跟随。

[设备管理](docs/luci-devices.png) · [手机端设备列表](docs/luci-mobile-devices.png) · [重新绑定](docs/luci-mobile-rebind.png)

### 判断代理是否生效

| 观察位置 | 能确认什么 |
|---|---|
| 运行概览 → 检测出口 | 路由器分别直连和通过节点请求 Cloudflare 的 HTTPS 检测地址。若有结果，显示两个出口 IP 和耗时。主检测失败会尝试 Google 的 204 地址，备用检测不会返回 IP。出口一致也可能是同一公网出口。 |
| 设备动态 → 连接日志 | 查看选中手机的连接时间、来源、目标 IP 和端口、协议、发送与回传字节数。出现「已回传」表示该条连接收到了实际下行数据，请结合「代理」或「直连」判断出口。网页是否加载、账号是否登录仍需应用自行确认。 |
| 连接中、等待超时、无回传、连接失败 | 首次发送满 12 秒仍无下行会显示「等待超时」，稍后收到响应会更新。连接无下行即结束时显示「无回传」。先检测出口，再检查节点、DNS 和相关网络设置。 |
| TCP 命中、UDP 转发或拦截、DNS 接管 | 防火墙计数，独立于日志。不能单凭命中判断节点是否成功。 |

日志仅在本次服务的内存中保留最近 120 条，按最后活动时间保留 15 分钟。清空、重启或重新应用会移除当前日志。TCP 在内部 SOCKS 握手完成后统计，UDP 每约 2 秒采样，可能漏掉极短的连接。普通 DNS 与被阻止的 UDP 单独计数。日志不解析内容，不记录网页路径和密码。日志和检测结果含网络地址，请勿公开分享。点「暂停刷新」可稳定查看列表，暂停不会影响转发。

[深色概览](docs/luci-dark.png) · [连接日志](docs/luci-logs.png) · [手机概览](docs/luci-mobile-home.png) · [手机日志](docs/luci-mobile-logs.png)

### 拉取和更新订阅

1. 在「节点与订阅 → 订阅」粘贴可信的公网链接。优先使用 HTTPS。若供应商只提供 `http://` 地址，勾选「允许本次通过 HTTP 拉取」，再点「拉取节点」。订阅地址支持域名、公网 IPv4、自定义端口、路径和查询参数。路由器使用 `curl` 直连，HTTPS 还需要可用的 CA 证书（通常为 `ca-bundle`）。
2. 搜索并选择节点。可先「测试所选节点」，检测在临时回环实例中进行，保留现有分流和配置。确认后选择保存。拉取失败、预览或测试操作都不会自动切换手机的代理。
3. 以后留空地址点「更新订阅」可手动重新拉取上次保存的链接。点「选择已拉取节点」可复用尚未过期的同源预览。预览有效期 30 分钟，保存在路由器私有内存盘目录，重启后失效。持久配置保存订阅链接及一个选中的节点。切换到其他来源并保存后不再保留该订阅链接。
4. 支持 Clash / Mihomo YAML、JSON、常见 Base64 或多行节点 URI，例如 VLESS、VMess、Trojan、SS、Hysteria2、AnyTLS、SOCKS5 和 HTTP 的常用形式。上限 2 MiB，订阅最多返回 512 个节点。仅包含远程引用的配置需先展开。不能识别的格式可能被略过，优先使用包含完整节点的 Clash Meta 订阅。

**HTTP 只对本次拉取有效。** HTTP 会明文传输订阅凭据和节点内容，途中可能被读取或篡改。更改地址或拉取完毕会清除勾选。使用保存的 HTTP 地址点击「更新订阅」前需重新勾选，「选择已拉取节点」只读取本机缓存。仅允许公网服务，每次重定向都会检查地址。允许 HTTP 跳转到 HTTPS，禁止 HTTPS 降级到 HTTP。

[HTTP 确认提示](docs/luci-http-subscription.png) · [订阅与测试](docs/luci-subscription.png) · [手机端订阅](docs/luci-mobile-settings.png) · [导入配置](docs/luci-import.png) · [手动代理](docs/luci-socks.png) · [深色输入框](docs/luci-socks-dark.png)

### 代理类型

| 选项 | 填写方式 |
|---|---|
| Mihomo | 粘贴 Mihomo 或 Clash 的 YAML、JSON，也可以选文件。点「解析节点」并选择一项。也可以拖放文件，或按 Ctrl / ⌘ + Enter 解析。有 8 个以上节点时会出现搜索框。若已有节点，先点「更换节点」。支持单节点、节点数组、`proxies` 列表和内联 `proxy-providers.payload`。 |
| SOCKS5 | 填写域名或 IP、端口、可选的账号密码，或从 `socks5://` 链接填入。需要节点也支持 UDP 才能转发 UDP。 |
| HTTP | 使用支持 CONNECT 的 HTTP 代理，可从 `http://` 和 `https://` 代理地址填入。HTTPS 代理使用 TLS 连接代理服务器。普通 HTTP 代理不转发 UDP。 |

**Mihomo 导入范围** 浏览器通过 WebAssembly 本地解析，路由器只保存选中的单个出站节点。原配置的全局路由、代理组、控制端口、TUN、规则和远程订阅引用不会载入。订阅链接请使用「订阅」页。切换导入的节点时重新粘贴配置。文件上限 2 MiB，单个节点约 24 KiB。请仅导入可信来源的配置。

### 网络选项

| 设置 | 行为 |
|---|---|
| 入站设备 | 默认取 LAN 的三层设备，通常是 `br-lan`。访客 Wi-Fi 使用不同网桥时应选对应设备。访客区域还需允许透明重定向后的本机输入。 |
| 阻止公网 UDP，默认 | 代理公网 TCP，拒绝普通公网 UDP，支持回退的 QUIC 应用通常会改走 TCP。依赖 UDP 的游戏或通话可能无法使用。 |
| 通过节点转发 UDP | 适用于支持 UDP 的节点。固件还要支持 nftables TProxy 和策略路由。插件先检查可用性，失败时不会静默改成 UDP 直连。 |
| 允许 UDP 直连 | 未代理的 UDP 会使用本地出口。不能与断线保护同时启用。 |
| 沿用原有 DNS，默认 | 不接管 TCP 或 UDP 的 53 端口。DNS 查询可能直接出网。 |
| 通过代理查询 DNS | 仅将选中手机的普通 53 端口查询交给 Mihomo，通常通过节点请求 Cloudflare DoH，规则模式下可让大陆域名使用本地 DNS。节点域名和 `.lan`、`.local`、`.home.arpa` 继续用系统解析。手机自带的加密 DNS 仍按其实际连接协议处理。 |
| 断线保护，默认关闭 | 开启后，内核退出或服务重启期间阻止所选设备的公网 TCP、UDP 转发。手动停用会解除保护。若沿用原 DNS，53 端口仍可直连。 |

**希望尽量避免中断时直连**，建议开启断线保护和通过代理查询 DNS，将 UDP 设为阻止或通过节点转发。断线保护依赖网关的 nftables 规则生效，无法覆盖手机移动数据、其他网关、启动早期、硬件绕过或外部清空整个防火墙的情况。该插件只处理经过网关的 TCP 和 UDP，不代理 ICMP。路由器管理地址、局域网私有地址、链路本地地址、组播和 CGNAT 地址默认直连。

## 版本与空间

| 文件位置 | 适用环境 | 大小 |
|---|---|---|
| `dist/arm64/*.apk` | 使用 apk 的 ARM64 固件，内置 Mihomo | 约 28 MiB |
| `dist/arm64/*.ipk` | 使用 opkg 的 ARM64 固件，内置 Mihomo | 约 28 MiB |
| `dist/lite/*.apk` 或 `*.ipk` | 已有兼容 Mihomo 可执行文件 | 约 6 MiB |

完整版内置 [Mihomo v1.19.36 Linux ARM64](https://github.com/MetaCubeX/mihomo/releases/tag/v1.19.36)。内核压缩保存，启用时解压到内存盘，大小约 60.2 MiB。Mac 脚本首次安装完整版会检查至少 40 MiB 闪存、64 MiB 临时盘空间和 96 MiB 可用内存。精简版建议至少留出 16 MiB 闪存。两份地理数据解包后合计约 11.5 MiB，使用闪存上的只读文件。内存盘与规则匹配共用系统 RAM。资源较紧张时优先复用已有内核。

精简版按顺序查找 `/usr/lib/phoneproxy/mihomo`、`/usr/bin/mihomo`、`/usr/sbin/mihomo`、`/etc/openclash/core/clash_meta` 和 `/etc/mihomo/mihomo`。仅复用可执行文件，服务另开独立进程。若已有 OpenClash、PassWall 等全局接管流量，请避免让其他插件同时接管这些设备。插件不会停掉其他服务。

### 手动安装

已使用本地密钥签名且路由器已信任对应公钥时，直接在 LuCI 上传签名 APK，或在路由器使用以下命令。所有 APK 均须先核对来源和校验值。[本地签名说明](docs/GitHub-Actions.md)列出了密钥和验证流程。

```sh
apk verify /tmp/luci-app-phoneproxy-arm64-signed-1.4.0-r1.apk
apk --no-network --repositories-file /dev/null add /tmp/luci-app-phoneproxy-arm64-signed-1.4.0-r1.apk
```

未签名的 GitHub 构建请按以下方法安装。在路由器执行 `command -v apk` 和 `command -v opkg` 确定包管理器。任选一个适用版本，在电脑上对照同一构建的 `SHA256SUMS` 校验，将该文件传到路由器 `/tmp/`。下面使用 GitHub 下载的完整版文件名。精简版请将 `arm64` 替换为 `lite`，从 Mac 离线包的 `dist/arm64/` 或 `dist/lite/` 手动取包时请使用实际文件名。在路由器 SSH 终端按包格式选择一条命令。优先使用 Mac 脚本，部分 LuCI 软件安装页面会拒绝本地未签名包。

```sh
# APK
apk --no-network --repositories-file /dev/null add --allow-untrusted /tmp/luci-app-phoneproxy-arm64-1.4.0-r1.apk

# IPK
opkg install /tmp/luci-app-phoneproxy-arm64_1.4.0-r1_all.ipk
```

手动安装成功后删除上传到 `/tmp` 的安装文件，以释放临时盘空间。插件依赖 LuCI、firewall4、rpcd，以及 ubus、nft、ip、df 等系统命令。固件原有的 LuCI 和 firewall4 可能仍自行依赖 ucode，请保留这些系统组件。若提示缺少依赖，请从当前 ZWRT 对应的软件源补齐。**不要将其他平台或其他内核版本的 kmod 强装到这台中兴上。**

## 排查与恢复

若更新后提示“无法载入本地解析模块”，请先强制刷新 LuCI。检查浏览器是否启用 WebAssembly，以及路由器上 `/www/luci-static/resources/phoneproxy/importer.wasm` 是否存在。设备选择与手动填写服务器仍可用于诊断。

| 现象 | 检查方法 |
|---|---|
| 手机列表没有无线设备 | 核对手机当前 Wi-Fi MAC，手动添加。列表会合并 iwinfo、hostapd、DHCP 及邻居表信息。租约仍存在不代表设备此刻在线。 |
| 运行中但计数为零 | 核对手机网关、MAC、入站设备和移动数据切换。重新打开应用发起新连接。中兴 NPU、硬件加速或流量分载可能使流量绕过标准规则，可在维护窗口临时关闭对应加速做对照。插件不会全局改动加速。 |
| 计数增加但网页打不开 | 计数表示规则命中，不能证明上游能访问外网。检查代理账号、端口、TLS 开关和节点可达性。若刚启用代理 DNS，检查节点能否访问 Cloudflare DoH。 |
| UDP 转发不可用 | 用默认的阻止公网 UDP 模式。确需 UDP 时使用与 ZWRT 内核完全匹配的 `kmod-nft-tproxy` 和依赖。检查策略路由表 163 及优先级 10942 有无冲突。 |
| 代理异常或监听冲突 | 检查回环 17939（临时检测）、17940（Mihomo）、透明 TCP 17941 和 18041–18071、UDP 17942、DNS 17953。若自动恢复仍失败，核对网桥及策略路由冲突后重新应用。 |
| 停用后个别应用未恢复 | 重新建立连接，必要时手机断开再连接 Wi-Fi。为保护其他终端，插件不清空全局连接跟踪表。 |

路由器 SSH 下查看状态、日志和规则。状态接口不返回密码或导入节点的完整配置。

```sh
ubus call phoneproxy status
ubus call phoneproxy devices
ubus call phoneproxy activity
ubus -t 28 call phoneproxy probe
logread -e phoneproxy
nft list table inet phoneproxy
nft list table inet phoneproxy_lock
```

若需要立即解除代理和保护，执行 `ubus call phoneproxy disable`。页面无法访问时也可执行以下命令停止服务并取消开机启动。

```sh
/etc/init.d/phoneproxy stop
/etc/init.d/phoneproxy disable
```

卸载时按对应包管理器选择一条命令。

```sh
apk del luci-app-phoneproxy
# 或
opkg remove luci-app-phoneproxy
```

配置保存在 `/etc/phoneproxy/config.json`，权限为 0600，包含可读的节点凭据和所保存的订阅链接。请使用可信局域网和 HTTPS 管理页面，并妥善保管路由器备份。卸载会保留配置，重装可能恢复原先的启用状态。若要彻底删除凭据，卸载后执行 `rm -f /etc/phoneproxy/config.json`，另行处理已有备份。

## 开发与验证

见[实现和验证记录](docs/验证记录.md)与[隔离测试环境说明](tests/lab/README.md)。插件源码遵循 GPL-3.0，Rust 依赖的版本和校验和记录在 [Cargo.lock](Cargo.lock)。Mihomo 发行信息和源码链接见 [NOTICE](packaging/NOTICE)。
