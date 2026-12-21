#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SDK_VERSION="${SDK_VERSION:-2.2.0}"
SDK_TAG="sdk-v${SDK_VERSION}"
VENDOR_DIR="${ROOT_DIR}/vendor"
SDK_DIR="${VENDOR_DIR}/sdk"
ZIP_NAME="MacExplorer-PluginSDK-${SDK_VERSION}.zip"
LOCAL_ZIP=""

if [[ "${1:-}" == "--local" && -n "${2:-}" ]]; then
  LOCAL_ZIP="$2"
fi

mkdir -p "${VENDOR_DIR}"
rm -rf "${SDK_DIR}" "${VENDOR_DIR}/${ZIP_NAME}" "${VENDOR_DIR}/MacExplorer-PluginSDK-${SDK_VERSION}"

if [[ -n "${LOCAL_ZIP}" ]]; then
  echo "Installing Mac Explorer Plugin SDK from local archive: ${LOCAL_ZIP}"
  cp "${LOCAL_ZIP}" "${VENDOR_DIR}/${ZIP_NAME}"
else
  echo "Downloading official Mac Explorer Plugin SDK ${SDK_VERSION} (${SDK_TAG})..."
  gh release download "${SDK_TAG}" -R 3egirlsdream/Mac-Explorer -p "${ZIP_NAME}" -D "${VENDOR_DIR}"
fi

unzip -q "${VENDOR_DIR}/${ZIP_NAME}" -d "${VENDOR_DIR}"
EXTRACTED_DIR="$(find "${VENDOR_DIR}" -maxdepth 1 -type d -name 'MacExplorer-PluginSDK-*' | head -n 1)"
if [[ -z "${EXTRACTED_DIR}" ]]; then
  echo "Failed to find extracted SDK directory under ${VENDOR_DIR}" >&2
  exit 1
fi
mv "${EXTRACTED_DIR}" "${SDK_DIR}"
rm -f "${VENDOR_DIR}/${ZIP_NAME}"

if command -v xattr >/dev/null 2>&1; then
  xattr -dr com.apple.quarantine "${SDK_DIR}/tools/mexplug-pack" 2>/dev/null || true
fi
chmod +x "${SDK_DIR}/tools/mexplug-pack"

echo "SDK ready at ${SDK_DIR}"
cat "${SDK_DIR}/sdk.json"
