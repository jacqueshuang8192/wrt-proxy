# OpenWrt SDK package. The default build reuses a separately installed Mihomo.
include $(TOPDIR)/rules.mk

PKG_NAME:=luci-app-phoneproxy
PKG_VERSION:=1.1.0
PKG_RELEASE:=1
PKG_LICENSE:=GPL-3.0-only
PKGARCH:=all

include $(INCLUDE_DIR)/package.mk

define Package/luci-app-phoneproxy
  SECTION:=luci
  CATEGORY:=LuCI
  SUBMENU:=3. Applications
  TITLE:=Per-device transparent proxy with Mihomo
  DEPENDS:=+luci-base +firewall4 +rpcd +ucode +ucode-mod-fs +ucode-mod-ubus +jsonfilter
endef

define Package/luci-app-phoneproxy/description
  Select Wi-Fi clients by MAC address and proxy their traffic through a
  dedicated Mihomo instance. Optional UDP proxying uses kmod-nft-tproxy.
endef

define Build/Prepare
endef

define Build/Compile
endef

define Package/luci-app-phoneproxy/install
	$(INSTALL_DIR) $(1)
	$(CP) ./root/* $(1)/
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
