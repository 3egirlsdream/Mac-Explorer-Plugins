#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PACK_TOOL="${ROOT_DIR}/vendor/sdk/tools/mexplug-pack"

if [[ ! -x "${PACK_TOOL}" ]]; then
  echo "SDK not found. Run ./scripts/setup-sdk.sh first." >&2
  exit 1
fi

build_one() {
  local slug="$1"
  local plugin_dir="${ROOT_DIR}/plugins/${slug}"
  if [[ ! -f "${plugin_dir}/plugin.json" ]]; then
    echo "Unknown plugin: ${slug}" >&2
    exit 1
  fi

  local entry version crate_name icon_file
  entry="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["entry"])' "${plugin_dir}/plugin.json")"
  version="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "${plugin_dir}/plugin.json")"
  icon_file="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("iconFile", ""))' "${plugin_dir}/plugin.json")"
  crate_name="${entry%.wasm}"

  echo "==> Building ${slug} (${crate_name})..."
  cargo build --manifest-path "${ROOT_DIR}/Cargo.toml" -p "${crate_name}" --target wasm32-wasip1 --release

  local stage_dir="${ROOT_DIR}/build/${slug}"
  rm -rf "${stage_dir}"
  mkdir -p "${stage_dir}"
  cp "${ROOT_DIR}/target/wasm32-wasip1/release/${entry}" "${stage_dir}/${entry}"
  cp "${plugin_dir}/plugin.json" "${stage_dir}/plugin.json"
  if [[ -n "${icon_file}" && -f "${plugin_dir}/${icon_file}" ]]; then
    mkdir -p "$(dirname "${stage_dir}/${icon_file}")"
    cp "${plugin_dir}/${icon_file}" "${stage_dir}/${icon_file}"
  elif [[ -f "${plugin_dir}/icon.png" ]]; then
    cp "${plugin_dir}/icon.png" "${stage_dir}/icon.png"
  fi

  local artifact_dir="${ROOT_DIR}/artifacts/${slug}"
  mkdir -p "${artifact_dir}/verification/outputs"
  local out_pkg="${artifact_dir}/${slug}-${version}.mexplug"
  rm -f "${out_pkg}"

  local pack_out
  pack_out="$("${PACK_TOOL}" "${stage_dir}" "${out_pkg}")"
  echo "${pack_out}"
  local sha
  sha="$(shasum -a 256 "${out_pkg}" | awk '{print $1}')"
  {
    echo "# Mac Explorer Plugin Artifact Checksum"
    echo "${sha}  ${slug}-${version}.mexplug"
    echo "# mexplug-pack output: ${pack_out}"
  } > "${artifact_dir}/SHA256SUMS.txt"
}

if [[ $# -eq 0 ]]; then
  for d in "${ROOT_DIR}"/plugins/*/; do
    [[ -f "${d}/plugin.json" ]] || continue
    build_one "$(basename "${d}")"
  done
else
  for slug in "$@"; do
    build_one "${slug}"
  done
fi
