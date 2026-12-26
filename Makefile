# OpenWrt SDK package. The default build reuses a separately installed Mihomo.
include $(TOPDIR)/rules.mk

PKG_NAME:=luci-app-phoneproxy
PKG_VERSION:=1.4.0
PKG_RELEASE:=1
PKG_LICENSE:=GPL-3.0-only
RUST_TARGET?=aarch64-unknown-linux-musl
GEO_REVISION:=401afc32425fd96507007ce5ec3fd440a4566535
GEOIP_HASH:=fded1433834a974a398e7c8f2841246df152badbbb69264e4c14b24b98a63a66
GEOSITE_HASH:=5a67d1b24133ff2ca10a90297c80f4bc57cbb0d8363efe05b22a361f355011fd

include $(INCLUDE_DIR)/package.mk

define Download/phoneproxy_ip
  FILE:=phoneproxy-$(GEO_REVISION)-country.mmdb
  URL:=https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/$(GEO_REVISION)
  URL_FILE:=country.mmdb
  HASH:=$(GEOIP_HASH)
endef
$(eval $(call Download,phoneproxy_ip))

define Download/phoneproxy_site
  FILE:=phoneproxy-$(GEO_REVISION)-geosite.dat
  URL:=https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/$(GEO_REVISION)
  URL_FILE:=geosite.dat
  HASH:=$(GEOSITE_HASH)
endef
$(eval $(call Download,phoneproxy_site))

define Package/luci-app-phoneproxy
  SECTION:=luci
  CATEGORY:=LuCI
  SUBMENU:=3. Applications
  TITLE:=Per-device transparent proxy with Mihomo
  DEPENDS:=@aarch64 +luci-base +firewall4 +rpcd
endef

define Package/luci-app-phoneproxy/description
  Select Wi-Fi clients by MAC address and proxy their traffic through a
  dedicated Mihomo instance. Optional UDP proxying uses kmod-nft-tproxy.
endef

define Build/Prepare
	$(INSTALL_DIR) $(PKG_BUILD_DIR)
	$(CP) ./Cargo.toml ./Cargo.lock ./.cargo ./crates $(PKG_BUILD_DIR)/
endef

define Build/Compile
	cd $(PKG_BUILD_DIR) && cargo build --locked --release --target $(RUST_TARGET) -p phoneproxy
	cd $(PKG_BUILD_DIR) && cargo build --locked --release --target wasm32-unknown-unknown -p phoneproxy-import
endef

define Package/luci-app-phoneproxy/install
	$(INSTALL_DIR) $(1)
	$(CP) ./root/* $(1)/
	$(INSTALL_DIR) $(1)/usr/libexec/rpcd
	$(INSTALL_BIN) $(PKG_BUILD_DIR)/target/$(RUST_TARGET)/release/phoneproxy $(1)/usr/libexec/rpcd/phoneproxy
	$(INSTALL_DATA) $(PKG_BUILD_DIR)/target/wasm32-unknown-unknown/release/phoneproxy_import.wasm $(1)/www/luci-static/resources/phoneproxy/importer.wasm
	$(INSTALL_DIR) $(1)/usr/share/phoneproxy
	$(INSTALL_DATA) $(DL_DIR)/phoneproxy-$(GEO_REVISION)-country.mmdb $(1)/usr/share/phoneproxy/Country.mmdb
	$(INSTALL_DATA) $(DL_DIR)/phoneproxy-$(GEO_REVISION)-geosite.dat $(1)/usr/share/phoneproxy/GeoSite.dat
	$(INSTALL_DATA) ./packaging/GEO-NOTICE $(1)/usr/share/phoneproxy/GEO-NOTICE
endef

define Package/luci-app-phoneproxy/postinst
#!/bin/sh
[ -n "$${IPKG_INSTROOT}" ] || /etc/init.d/rpcd reload >/dev/null 2>&1 || :
exit 0
endef

define Package/luci-app-phoneproxy/postrm
#!/bin/sh
[ -n "$${IPKG_INSTROOT}" ] && exit 0
rm -f /tmp/luci-indexcache.* /tmp/luci-indexcache
/etc/init.d/rpcd reload >/dev/null 2>&1 || :
exit 0
endef

$(eval $(call BuildPackage,luci-app-phoneproxy))
