#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SDK_VERSION="${SDK_VERSION:-2.0.3}"
SDK_TAG="sdk-v${SDK_VERSION}"
VENDOR_DIR="${ROOT_DIR}/vendor"
SDK_DIR="${VENDOR_DIR}/sdk"
ZIP_NAME="MacExplorer-PluginSDK-${SDK_VERSION}.zip"

mkdir -p "${VENDOR_DIR}"
rm -rf "${SDK_DIR}" "${VENDOR_DIR}/${ZIP_NAME}" "${VENDOR_DIR}/MacExplorer-PluginSDK-${SDK_VERSION}"

echo "Downloading official Mac Explorer Plugin SDK ${SDK_VERSION} (${SDK_TAG})..."
gh release download "${SDK_TAG}" -R 3egirlsdream/Mac-Explorer -p "${ZIP_NAME}" -D "${VENDOR_DIR}"

unzip -q "${VENDOR_DIR}/${ZIP_NAME}" -d "${VENDOR_DIR}"
mv "${VENDOR_DIR}/MacExplorer-PluginSDK-${SDK_VERSION}" "${SDK_DIR}"
rm -f "${VENDOR_DIR}/${ZIP_NAME}"

if command -v xattr >/dev/null 2>&1; then
  xattr -dr com.apple.quarantine "${SDK_DIR}/tools/mexplug-pack" 2>/dev/null || true
fi
chmod +x "${SDK_DIR}/tools/mexplug-pack"

echo "SDK ${SDK_VERSION} ready at ${SDK_DIR}"
cat "${SDK_DIR}/sdk.json"
