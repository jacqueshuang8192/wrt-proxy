# 手机代理 · luci-app-phoneproxy 1.2.0

在路由器上选择一台或多台手机，让选中的设备通过同一个 Mihomo 节点上网。其他设备维持原有网络设置。手机不需要安装客户端，也无需手动设置系统代理。

**1.2.0 采用 Rust。** 路由器上的 Rust 原生程序负责设备发现、策略校验、规则生成、配置保存和 Mihomo 进程管理。浏览器里的 Rust WebAssembly 模块处理 YAML、JSON、代理地址和 MAC 地址。LuCI 保留浏览器端 JavaScript 和 CSS，网络转发继续使用 Mihomo。项目构建及路由器运行均不需要 Node.js 或 npm。

[查看 GitHub 构建与下载](https://github.com/jacqueshuang8192/wrt-proxy/actions/workflows/openwrt.yml) · [Rust 后端](crates/phoneproxy/src/main.rs) · [Rust 导入器](crates/importer/src/lib.rs)

![代理输入框、设备选择与保存栏](docs/luci-socks.png)

目标设备为 **中兴 ZTE ZXHN G7615AV5**，目标固件为 **ZWRT 25.12-SNAPSHOT r38569+1267-7e5ef9ddf2**，平台为 `zte/zx279133`。软件已在独立的 ARM64 OpenWrt 25.12.7 和 24.10.8 虚拟机上验证。尚未在中兴原机、7.3.10 定制内核或厂商 NPU 上实测。

## 获取安装包

已经下载 APK 或 IPK 的用户可以直接按下方的「手动安装」操作。使用 GitHub 构建时，请打开 **Actions → Build OpenWrt packages**，选择一次成功运行，从摘要中下载与路由器对应的包。每台路由器只安装一个包。

| 管理器 | ARM64 完整版 | ARM64 已有 Mihomo |
|---|---|---|
| apk，通常为 OpenWrt 25.12 | `luci-app-phoneproxy-arm64-1.2.0-r1.apk` | `luci-app-phoneproxy-lite-1.2.0-r1.apk` |
| opkg，通常为 OpenWrt 24.10 | `luci-app-phoneproxy-arm64_1.2.0-r1_all.ipk` | `luci-app-phoneproxy-lite_1.2.0-r1_all.ipk` |

- ZWRT 可能定制了软件包管理器。先在路由器 SSH 终端执行 `command -v apk || command -v opkg` 和 `uname -m`。显示 apk 和 aarch64 时，可选第一行的 ARM64 完整版。
- [GitHub Actions 配置](.github/workflows/openwrt.yml)和[构建操作说明](docs/GitHub-Actions.md)均随源码提供。若只有源码，先运行工作流生成安装包。Mac 安装脚本需要离线 ZIP 内的 `dist` 目录。
- ARM64 完整版和 ARM64 精简版都包含 Rust 后端及 WebAssembly 模块，只有完整版包含 Mihomo。原有 1.1.0 的 JSON 配置可直接沿用，升级后请强制刷新浏览器。为确保安装包对应原机，请以 `uname -m` 返回的 `aarch64` 或 `arm64` 为准。
- 安装后执行 `/usr/libexec/rpcd/phoneproxy --version` 可核对后端版本。`ubus call phoneproxy status` 会显示 `"backend": "rust"` 和 `"version": "1.2.0"`。

## 在 Mac 上安装

1. Mac 连接这台路由器的局域网，确认可以用 SSH 登录路由器的 root 账号。只需要局域网 SSH，无需开放公网管理。
2. 如果下载了 ZIP，先完整解压。双击 **安装手机代理.command**。也可以在终端键入 `sh` 加一个空格，把这个文件拖进终端，然后按回车。
3. 输入 ZWRT 管理地址，例如 `192.168.1.1`，不带协议和路径。SSH 默认端口为 22。首次连接请确认主机指纹，按终端提示输入路由器密码。输入密码时屏幕不会显示字符。
4. 看到安装成功后，刷新 LuCI，进入 **服务 → 手机代理**。若菜单暂未出现，重新登录一次。首次安装默认停用。

脚本从旁边的 `dist` 目录选择安装包，检查路由器架构、LuCI、firewall4、可用空间和已有内核，上传前后核对 SHA-256。APK 安装在本地调用中允许这一份未签名的包，不修改软件源、签名设置、无线配置、DHCP 或默认路由。有 SSH 密钥时会优先使用系统 SSH 的现有配置。

如果已在工程目录中，也可以运行以下命令。请换成自己的管理地址和 SSH 端口。

```sh
sh ./安装手机代理.command 192.168.1.1 22
```

## 第一次使用

1. **确认路由器是手机的上网网关。** 如果中兴仅作桥接 AP，实际网关在另一台设备上，应在网关处部署。网关需能看到手机本身的源 MAC。
2. 在手机当前 Wi-Fi 详情中查看私有地址或随机 MAC。建议将本网络的私有地址设为固定。DHCP 变化无需重新配置，手机轮换 MAC 后需要重新选择。
3. 在「选择设备」中勾选手机。可按名称、IP、MAC 搜索，或切换「仅 Wi-Fi」「已选」筛选。无线驱动支持时会显示 Wi-Fi 名称。设备只显示为局域网也能使用。若列表里没有该手机，可手动输入当前网络的 MAC，再点击「添加」。
4. 选择代理类型并填入自己的可用节点。安装包不提供上游代理账号。
5. 第一次建议保留默认网络选项。点「保存并启用」后，重新打开手机上的应用并发起新连接。确认 TCP 连接数增加，再用另一台未选中的设备对照出口地址。切换代理前后已有连接可能保持原路径。
6. 想恢复直连时点「停用代理」。此操作同时解除断线保护，保留配置供下次启用。

**如何看状态。** 顶部显示路由器当前生效的出口和计数器。下方表单可先编辑，看到「未保存」时可点「还原」撤回本次编辑。停用代理后仍可继续编辑。密码框的眼睛按钮只显示刚输入的内容，不会从路由器读取已保存密码。

![真实 LuCI 测试界面，设备名称和无线关联来自实验环境](docs/luci-desktop.png)

另有[配置导入](docs/luci-import.png)、[深色输入框](docs/luci-socks-dark.png)、[深色界面](docs/luci-dark.png)、[手机选择设备](docs/luci-mobile-devices.png)和[手机填写代理](docs/luci-mobile-settings.png)截图。截图中的地址只用于隔离测试。

### 代理类型

| 选项 | 填写方式 |
|---|---|
| Mihomo | 粘贴 Mihomo 或 Clash 的 YAML、JSON，也可以选文件。点「解析节点」并选择一项。也可以拖放文件，或按 Ctrl / ⌘ + Enter 解析。有 8 个以上节点时会出现搜索框。若已有节点，先点「更换节点」。支持单节点、节点数组、`proxies` 列表和内联 `proxy-providers.payload`。 |
| SOCKS5 | 填写域名或 IP、端口、可选的账号密码，或从 `socks5://` 链接填入。需要节点也支持 UDP 才能转发 UDP。 |
| HTTP | 使用支持 CONNECT 的 HTTP 代理，可从 `http://` 和 `https://` 代理地址填入。HTTPS 代理使用 TLS 连接代理服务器。普通 HTTP 代理不转发 UDP。 |

**Mihomo 导入范围** 浏览器通过 WebAssembly 本地解析，路由器只保存选中的单个出站节点。原配置的全局路由、代理组、控制端口、TUN、规则和远程订阅引用不会载入。若只有订阅链接，请先在现有客户端导出包含实际节点的配置。切换导入的节点时重新粘贴配置。文件上限 2 MiB，单个节点约 24 KiB。请仅导入可信来源的配置。

### 网络选项

| 设置 | 行为 |
|---|---|
| 入站设备 | 默认取 LAN 的三层设备，通常是 `br-lan`。访客 Wi-Fi 使用不同网桥时应选对应设备。访客区域还需允许透明重定向后的本机输入。 |
| 阻止公网 UDP，默认 | 代理公网 TCP，拒绝普通公网 UDP，支持回退的 QUIC 应用通常会改走 TCP。依赖 UDP 的游戏或通话可能无法使用。 |
| 通过节点转发 UDP | 适用于支持 UDP 的节点。固件还要支持 nftables TProxy 和策略路由。插件先检查可用性，失败时不会静默改成 UDP 直连。 |
| 允许 UDP 直连 | 未代理的 UDP 会使用本地出口。不能与断线保护同时启用。 |
| 沿用原有 DNS，默认 | 不接管 TCP 或 UDP 的 53 端口。DNS 查询可能直接出网。 |
| 通过代理查询 DNS | 仅将选中手机的普通 53 端口查询交给 Mihomo，通过节点请求 Cloudflare DoH。节点域名和 `.lan`、`.local`、`.home.arpa` 继续用系统解析。手机自带的加密 DNS 仍按其实际连接协议处理。 |
| 断线保护，默认关闭 | 开启后，内核退出或服务重启期间阻止所选设备的公网 TCP、UDP 转发。手动停用会解除保护。若沿用原 DNS，53 端口仍可直连。 |

**希望尽量避免中断时直连**，建议开启断线保护和通过代理查询 DNS，将 UDP 设为阻止或通过节点转发。断线保护依赖网关的 nftables 规则生效，无法覆盖手机移动数据、其他网关、启动早期、硬件绕过或外部清空整个防火墙的情况。该插件只处理经过网关的 TCP 和 UDP，不代理 ICMP。路由器管理地址、局域网私有地址、链路本地地址、组播和 CGNAT 地址默认直连。

## 版本与空间

| 文件位置 | 适用环境 | 大小 |
|---|---|---|
| `dist/arm64/*.apk` | 使用 apk 的 ARM64 固件，内置 Mihomo | 约 22.4 MiB |
| `dist/arm64/*.ipk` | 使用 opkg 的 ARM64 固件，内置 Mihomo | 约 22.4 MiB |
| `dist/lite/*.apk` 或 `*.ipk` | 已有兼容 Mihomo 可执行文件 | 约 610 KiB |

完整版内置 [Mihomo v1.19.36 Linux ARM64](https://github.com/MetaCubeX/mihomo/releases/tag/v1.19.36)。内核压缩保存，启用时解压到内存盘，大小约 60.2 MiB。Mac 脚本首次安装完整版会检查至少 26 MiB 闪存、64 MiB 临时盘空间和 96 MiB 可用内存。内存盘占用系统 RAM。资源较紧张时优先复用已有内核。

精简版按顺序查找 `/usr/lib/phoneproxy/mihomo`、`/usr/bin/mihomo`、`/usr/sbin/mihomo`、`/etc/openclash/core/clash_meta` 和 `/etc/mihomo/mihomo`。仅复用可执行文件，服务另开独立进程。若已有 OpenClash、PassWall 等全局接管流量，请避免让其他插件同时接管这些设备。插件不会停掉其他服务。

### 手动安装

在路由器执行 `command -v apk` 和 `command -v opkg` 确定包管理器。任选一个适用版本，在电脑上对照同一构建的 `SHA256SUMS` 校验，将该文件传到路由器 `/tmp/`。下面使用 GitHub 下载的完整版文件名。精简版请将 `arm64` 替换为 `lite`，从 Mac 离线包的 `dist/arm64/` 或 `dist/lite/` 手动取包时请使用实际文件名。在路由器 SSH 终端按包格式选择一条命令。优先使用 Mac 脚本，部分 LuCI 软件安装页面会拒绝本地未签名包。

```sh
# APK
apk --no-network --repositories-file /dev/null add --allow-untrusted /tmp/luci-app-phoneproxy-arm64-1.2.0-r1.apk

# IPK
opkg install /tmp/luci-app-phoneproxy-arm64_1.2.0-r1_all.ipk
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
| 代理异常或监听冲突 | 检查本机 17941、17942、17953 端口。插件不开放通用 HTTP、SOCKS 或控制面板端口。日常刷新使用 `fw4 reload`。如果曾整体清空防火墙规则，请重新应用设置。 |
| 停用后个别应用未恢复 | 重新建立连接，必要时手机断开再连接 Wi-Fi。为保护其他终端，插件不清空全局连接跟踪表。 |

路由器 SSH 下查看状态、日志和规则。状态接口不返回密码或导入节点的完整配置。

```sh
ubus call phoneproxy status
ubus call phoneproxy devices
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

配置保存在 `/etc/phoneproxy/config.json`，权限为 0600，包含可读的节点凭据。请使用可信局域网和 HTTPS 管理页面，并妥善保管路由器备份。卸载会保留配置，重装可能恢复原先的启用状态。若要彻底删除凭据，卸载后执行 `rm -f /etc/phoneproxy/config.json`，另行处理已有备份。

## 开发与验证

见[实现和验证记录](docs/验证记录.md)与[隔离测试环境说明](tests/lab/README.md)。插件源码遵循 GPL-3.0，Rust 依赖的版本和校验和记录在 [Cargo.lock](Cargo.lock)。Mihomo 发行信息和源码链接见 [NOTICE](packaging/NOTICE)。
