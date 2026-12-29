# GitHub Actions 打包

[工作流源码](../.github/workflows/openwrt.yml)使用 GitHub 托管的 Ubuntu 24.04 运行器。打包机不需要接入家中路由器，不需要填写 SSH 密码、节点信息或订阅链接。工作流只申请仓库内容读取权限，不会自动发布到 GitHub Releases。

## 在仓库中运行

1. 如果拿到的是 `PhoneProxy-GitHub-1.8.0.zip`，请先解压。确认仓库根目录同时包含 `.github/workflows/openwrt.yml`、`Makefile`、`root/`、`tools/`、`crates/`、`.cargo/config.toml`、`Cargo.toml` 和 `Cargo.lock`。macOS 在 Finder 中按 ⌘ + Shift + . 可显示隐藏文件。
2. 将**解压后的源码**提交到自己的 GitHub 仓库。请保留隐藏的 `.github` 目录。无需提交 `target/`、`.work/` 或 `dist/`。工作流会重新生成这些构建产物。
3. 在 GitHub **Actions → Build OpenWrt packages** 里查看结果。推送到 `main`、`master`、推送 `v*` 标签或提交 PR 会触发构建。工作流文件进入默认分支后，也可点 **Run workflow** 手动运行。
4. 在运行摘要点击所需的 APK 或 IPK。每个文件以原格式单独上传。完整 Mac 离线包已经是 ZIP，解压后可使用安装脚本。校验请下载同次运行的 `SHA256SUMS`。
5. 在目标路由器上按 [安装说明](../README.md) 确认包管理器和 CPU。定制固件优先以实际命令和架构为准。完整版仅适用于 ARM64。

### 源码结构

```text
.github/workflows/openwrt.yml
Makefile
root/                        LuCI 视图、样式、访问权限和 procd 启动入口
crates/phoneproxy/           Rust rpcd 接口、设备发现、配置、分流和进程管理
crates/importer/             浏览器端和路由器端共用的 Rust 解析器
crates/common/               原生与 WASM 共用地址校验
.cargo/config.toml           ARM64 musl 链接器和 WASM 内存上限
Cargo.toml / Cargo.lock      Rust 工作空间与已锁定依赖
packaging/                   安装、卸载和架构检查脚本
tools/ci.py                  下载校验、ARM64 虚拟机和试安装
tools/build.py               APK、IPK 生成与版本信息
tools/sign.py                使用本地密钥签名，GitHub 构建不调用此脚本
tools/release.py             离线 ZIP、源码 ZIP 和独立下载文件
tests/                       单元测试和网络实验
```

### 包与校验

| 文件标记 | 用途 |
|---|---|
| `-arm64-*.apk` | apk，含 Linux ARM64 Mihomo |
| `-arm64_*.ipk` | opkg，含 Linux ARM64 Mihomo |
| `-lite-*.apk` / `-lite_*.ipk` | ARM64 路由器已装可用的 Mihomo |
| `PhoneProxy-ZWRT-*.zip` | Mac 安装脚本、四个安装包、源码和文档 |
| `SHA256SUMS` | 上述五份独立下载的 SHA-256 |

GitHub 直接下载的包名带有 `arm64` 或 `lite`，便于区分。两个版本在包管理器中的名称相同，只需安装一个。离线 ZIP 里按子目录分开，使用 ZIP 内自己的校验清单。

在同一目录保存一份安装包和校验清单后，可以在 Mac 终端逐个验证。请按实际文件名修改命令。

```sh
grep '  luci-app-phoneproxy-arm64-1.8.0-r1.apk$' SHA256SUMS | shasum -a 256 -c -
```

包不含官方签名。若 LuCI 拒绝未签名的 APK，请核对来源和校验结果后仅对该本地文件使用 `apk add --allow-untrusted`。无需修改全局认证配置。

## 构建和验证流程

- Actions 固定到提交 SHA，Rust 依赖由 Cargo.lock 锁定，Cargo 执行格式、Clippy、单元测试和交叉编译。在安装包生成前运行测试和 ShellCheck。
- 下载官方 OpenWrt 25.12.7 和 24.10.8 的 ARM64 内核及根文件系统、Alpine 3.23.0 最小根文件系统、Mihomo v1.19.36，以及 Makefile 固定版本的 GeoSite.dat 和 Country.mmdb。脚本逐个验证预先固定的 SHA-256。任何输入不匹配都会停止构建。
- 启动无公网出口的 QEMU ARM64 虚拟机。仅将 SSH 转发到运行器的回环地址，使用临时密钥。APK 使用隔离目录中的 apk-tools v3，IPK 按 OpenWrt 的三成员格式生成。打包过程不改动运行器的包管理器设置。
- 在虚拟机中试装，逐文件核对校验值。每种包均验证初始状态、动态组空候选、Tailscale 出口登记与删除、拒绝非法地址和未授权启用，以及卸载。远程构建无需 Tailscale 账号或密钥。完整版还会启用虚拟测试设备的规则，分别验证跟随公共策略、独立应用规则和已暂停的三个测试 MAC，检查离线预览和被动诊断，确认核心、地理数据库、日志接口、保护表和丢失规则恢复后停用。虚拟机不向真实上游代理发送数据。
- 两个版本的试装都会检查 Rust 程序、WASM 模块和页面的摘要，确认 rpcd 返回的后端为 Rust 且版本正确。只有检查通过才会上传安装文件。项目使用 [upload-artifact 的单文件上传模式](https://github.com/actions/upload-artifact/blob/cf430e030ddbb5b0abf93d22962f4752f3646cd9/README.md#upload-an-individual-file-unzipped)。手动运行方法见 [GitHub 官方说明](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/manually-run-a-workflow)。

## 在 Linux 上复现

使用有 Python 3.10+、Rust 1.92.0、curl、SSH 客户端、ShellCheck 和 `qemu-system-aarch64` 的环境。无需 KVM。以下命令在仓库根目录运行。

```sh
rustup toolchain install 1.92.0 --profile minimal --component rustfmt,clippy --target aarch64-unknown-linux-musl,wasm32-unknown-unknown
export RUSTUP_TOOLCHAIN=1.92.0
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
python3 -u tools/ci.py
python3 tools/release.py
(cd dist/downloads && sha256sum -c SHA256SUMS)
```

所有独立下载文件生成在 `dist/downloads/`，源码压缩包在 `dist/`。本地已有镜像时可用 `--cache` 指定缓存目录，每次仍校验摘要。更新版本时修改 `Makefile` 中的 `PKG_VERSION` 和 `PKG_RELEASE`，同步 Cargo 工作空间版本、Cargo.lock 及文档。标签格式示例为 `v1.8.0`，与 `PKG_VERSION` 不一致会停止打包。


## 本地签名 APK

只在可信的本机对自己构建和核验过的 APK 签名。默认工作流只发布未签名的通用包。签名私钥留在仓库外，不参与 GitHub Actions、源码 ZIP 或路由器安装。

1. 本机运行上述 `tools/ci.py` 并确认四个安装测试全部通过。准备与 apk-tools v3 兼容的本地签名私钥 `~/.config/wrt-proxy/signing/phoneproxy.key`（权限 0600）和对应的 PEM 公钥 `phoneproxy.pem`。已配置过签名的用户请继续使用同一密钥。
2. 运行 `python3 tools/sign.py`。脚本核对已缓存的虚拟机镜像和本次构建的包摘要，在无公网连接的一次性虚拟机内存盘中签名，随后分别用 apk-tools 和 OpenWrt 验证。可用 `--qemu` 指定可信的 QEMU 路径。
3. 结果位于 `dist/signed/`，包含当前版本的两个签名 APK、`wrt-proxy.pem` 公钥及 `SHA256SUMS`。先通过可信渠道核对公钥指纹。只有公钥可放到路由器的 `/etc/apk/keys/`，不要把私钥复制到路由器。信任一个公钥会让该密钥签出的其他包也能通过验证。
4. 确认路由器已信任对应公钥后再用 `apk verify` 验证，并按 [安装说明](../README.md) 安装。若遇到 `UNTRUSTED signature`，请先检查是否选错文件或公钥。更换软件源不会给本地包签名。


### 地理数据

`Makefile` 的 `GEO_REVISION`、`GEOIP_HASH` 和 `GEOSITE_HASH` 同时约束 SDK 和 Python 构建。CI 将两份文件缓存到 `.work/cache`，两个安装包变体均内置数据。离线单独运行 `tools/build.py` 时请先用 `tools/ci.py` 准备缓存，或以 `--cache` 指向已校验的 `country.mmdb` 和 `geosite.dat` 所在目录。

更新快照时同步生成 `crates/phoneproxy/src/geoip.txt` 与 `geosite.txt`。两份索引对应 MMDB 的国家或服务代码和 GeoSite 的分类名。同步核对 Rust 模块中的数据大小、日期和 [来源说明](../packaging/GEO-NOTICE)，再验证双终端真实命中。
