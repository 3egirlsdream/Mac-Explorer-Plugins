use base64::{engine::general_purpose::STANDARD as B64, Engine};

const START_MARKER: &str = "MEXP_CAPSULE_B64_START:";
const END_MARKER: &str = ":MEXP_CAPSULE_B64_END";

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn extract_from_html(html: &str) -> Option<Vec<u8>> {
    let start = html.find(START_MARKER)? + START_MARKER.len();
    let end = html[start..].find(END_MARKER)? + start;
    let b64: String = html[start..end].chars().filter(|c| !c.is_whitespace()).collect();
    B64.decode(&b64).ok()
}

pub fn build_self_decrypt_html(
    title: &str,
    note: Option<&str>,
    hint: Option<&str>,
    item_count: usize,
    capsule_bytes: &[u8],
    hdr_bytes: &[u8],
    ciphertext: &[u8],
) -> String {
    let title_esc = html_escape(title);
    let note_html = match note.filter(|s| !s.trim().is_empty()) {
        Some(n) => format!("<div class=\"note\">{}</div>", html_escape(n.trim())),
        None => String::new(),
    };
    let hint_html = match hint.filter(|s| !s.trim().is_empty()) {
        Some(h) => format!("<div class=\"hint\">密码提示：{}</div>", html_escape(h.trim())),
        None => String::new(),
    };
    let capsule_b64 = B64.encode(capsule_bytes);
    let hdr_b64 = B64.encode(hdr_bytes);
    let ct_b64 = B64.encode(ciphertext);

    format!(
        r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{title_esc} · 密信胶囊</title>
<style>
:root{{--bg:#f5f5f7;--card:#ffffff;--fg:#1d1d1f;--muted:#6e6e73;--line:#e5e5ea;--accent:#0071e3;--accent-h:#0077ed;--soft:#f2f2f7;--ok:#16a34a;--err:#dc2626;color-scheme:light dark}}
@media(prefers-color-scheme:dark){{:root{{--bg:#0f1115;--card:#1a1d24;--fg:#f5f5f7;--muted:#98989d;--line:#2c303a;--accent:#2997ff;--accent-h:#40a3ff;--soft:#252932}}}}
*{{box-sizing:border-box}}
body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;padding:24px;background:var(--bg);color:var(--fg);font-family:-apple-system,BlinkMacSystemFont,"SF Pro Text","PingFang SC","Helvetica Neue",sans-serif;-webkit-font-smoothing:antialiased}}
.card{{width:100%;max-width:520px;background:var(--card);border-radius:18px;padding:28px;box-shadow:0 12px 36px rgba(0,0,0,.09)}}
.badge{{display:inline-flex;align-items:center;gap:6px;padding:4px 10px;border-radius:999px;background:var(--soft);color:var(--muted);font-size:12px;font-weight:500}}
h1{{margin:14px 0 6px;font-size:21px;font-weight:600;letter-spacing:-.01em;word-break:break-word}}
.meta{{font-size:13px;color:var(--muted);margin-bottom:14px}}
.note{{padding:10px 12px;border-radius:10px;background:var(--soft);font-size:13px;line-height:1.5;margin:12px 0}}
.hint{{font-size:12px;color:var(--muted);margin:0 0 14px}}
.row{{display:flex;gap:8px;margin-top:14px}}
input[type=password],input[type=text]{{flex:1;height:40px;padding:0 12px;border-radius:10px;border:1px solid var(--line);background:var(--soft);color:var(--fg);font-size:14px;outline:none}}
input:focus{{border-color:var(--accent)}}
button{{height:40px;padding:0 16px;border-radius:10px;border:0;font-size:14px;font-weight:500;cursor:pointer;transition:opacity .15s,background .15s}}
.btn-p{{background:var(--accent);color:#fff}}
.btn-p:hover{{background:var(--accent-h)}}
.btn-p:disabled{{opacity:.55;cursor:wait}}
.btn-s{{background:var(--soft);color:var(--fg)}}
.btn-sm{{height:30px;padding:0 11px;font-size:12px;border-radius:8px}}
.status{{margin-top:12px;font-size:13px;min-height:18px}}
.err{{color:var(--err)}}
.ok{{color:var(--ok)}}
.files{{margin-top:18px;border-top:1px solid var(--line);padding-top:14px;display:none}}
.file-item{{display:flex;align-items:center;justify-content:space-between;gap:10px;padding:10px 12px;border-radius:10px;background:var(--soft);margin-bottom:8px}}
.file-info{{min-width:0;flex:1}}
.file-name{{font-size:13px;font-weight:500;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
.file-size{{font-size:11px;color:var(--muted);margin-top:2px}}
.file-ops{{display:flex;gap:6px;flex-shrink:0}}
.preview{{margin-top:12px;padding:12px;border-radius:12px;background:var(--soft);display:none;max-height:360px;overflow:auto}}
.preview img{{max-width:100%;border-radius:8px;display:block;margin:0 auto}}
.preview pre{{margin:0;white-space:pre-wrap;word-break:break-word;font-size:12px;font-family:ui-monospace,SFMono-Regular,Menlo,monospace}}
.foot{{margin-top:18px;font-size:11px;color:var(--muted);text-align:center}}
</style>
</head>
<body>
<main class="card">
  <div class="badge">🔒 AES-256-GCM 离线密信胶囊 · 零上传</div>
  <h1>{title_esc}</h1>
  <div class="meta">共加密封存 {item_count} 个文件 · 文件名与内容均已隐藏加密</div>
  {note_html}
  {hint_html}
  <form id="unlockForm" class="row">
    <input id="pwd" type="password" placeholder="输入解密口令…" autocomplete="off" required>
    <button id="togglePwd" type="button" class="btn-s" title="显示或隐藏口令">显示</button>
    <button id="unlockBtn" type="submit" class="btn-p">解密</button>
  </form>
  <div id="status" class="status"></div>
  <section id="filesBox" class="files">
    <div style="display:flex;align-items:center;justify-content:space-between;margin-bottom:10px">
      <strong id="filesTitle" style="font-size:14px">已解密文件</strong>
      <button id="dlAllBtn" type="button" class="btn-p btn-sm" style="display:none">全部打包下载 (.zip)</button>
    </div>
    <div id="fileList"></div>
    <div id="previewBox" class="preview"></div>
  </section>
  <div class="foot">由 Mac Explorer 密信胶囊本地生成 · 无需安装任何软件，浏览器完全离线解密</div>
</main>
<script id="mexp-capsule" type="text/plain">{START_MARKER}{capsule_b64}{END_MARKER}</script>
<script id="mexp-hdr" type="text/plain">{hdr_b64}</script>
<script id="mexp-ct" type="text/plain">{ct_b64}</script>
<script>
(() => {{
const b64ToBytes = s => {{
  const bin = atob(s.trim()), out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}};
const fmtSize = n => n < 1024 ? n + ' B' : n < 1048576 ? (n / 1024).toFixed(1) + ' KB' : (n / 1048576).toFixed(2) + ' MB';

// Compact pure-JS SHA-256 + HMAC + PBKDF2 + AES-256-GCM fallback for restricted file:// WebViews
const PureCrypto = (() => {{
  const K = new Uint32Array([0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,0xd807aa98,0x12835b01,0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,0x06ca6351,0x14292967,0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,0x19a4c116,0x1e376c08,0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2]);
  const ror = (x, n) => (x >>> n) | (x << (32 - n));
  function sha256(msg) {{
    const l = msg.length, bitLen = l * 8;
    const padLen = ((l + 9 + 63) >> 6) << 6;
    const b = new Uint8Array(padLen);
    b.set(msg); b[l] = 0x80;
    const dv = new DataView(b.buffer);
    dv.setUint32(padLen - 8, Math.floor(bitLen / 0x100000000), false);
    dv.setUint32(padLen - 4, bitLen >>> 0, false);
    let h0=0x6a09e667,h1=0xbb67ae85,h2=0x3c6ef372,h3=0xa54ff53a,h4=0x510e527f,h5=0x9b05688c,h6=0x1f83d9ab,h7=0x5be0cd19;
    const w = new Uint32Array(64);
    for (let o = 0; o < padLen; o += 64) {{
      for (let i = 0; i < 16; i++) w[i] = dv.getUint32(o + i * 4, false);
      for (let i = 16; i < 64; i++) {{
        const s0 = ror(w[i-15],7)^ror(w[i-15],18)^(w[i-15]>>>3);
        const s1 = ror(w[i-2],17)^ror(w[i-2],19)^(w[i-2]>>>10);
        w[i] = (w[i-16] + s0 + w[i-7] + s1) >>> 0;
      }}
      let a=h0,bb=h1,c=h2,d=h3,e=h4,f=h5,g=h6,h=h7;
      for (let i = 0; i < 64; i++) {{
        const S1 = ror(e,6)^ror(e,11)^ror(e,25);
        const ch = (e&f)^((~e)&g);
        const t1 = (h + S1 + ch + K[i] + w[i]) >>> 0;
        const S0 = ror(a,2)^ror(a,13)^ror(a,22);
        const maj = (a&bb)^(a&c)^(bb&c);
        const t2 = (S0 + maj) >>> 0;
        h=g; g=f; f=e; e=(d+t1)>>>0; d=c; c=bb; bb=a; a=(t1+t2)>>>0;
      }}
      h0=(h0+a)>>>0; h1=(h1+bb)>>>0; h2=(h2+c)>>>0; h3=(h3+d)>>>0;
      h4=(h4+e)>>>0; h5=(h5+f)>>>0; h6=(h6+g)>>>0; h7=(h7+h)>>>0;
    }}
    const out = new Uint8Array(32), od = new DataView(out.buffer);
    [h0,h1,h2,h3,h4,h5,h6,h7].forEach((v,i)=>od.setUint32(i*4,v,false));
    return out;
  }}
  function hmacSha256(key, data) {{
    const k = new Uint8Array(64);
    k.set(key.length > 64 ? sha256(key) : key);
    const ip = new Uint8Array(64 + data.length), op = new Uint8Array(96);
    for (let i = 0; i < 64; i++) {{ ip[i] = k[i] ^ 0x36; op[i] = k[i] ^ 0x5c; }}
    ip.set(data, 64); op.set(sha256(ip), 64);
    return sha256(op);
  }}
  function pbkdf2Sha256(passBytes, salt, iters) {{
    const sb = new Uint8Array(salt.length + 4);
    sb.set(salt); sb[salt.length + 3] = 1;
    let u = hmacSha256(passBytes, sb);
    const out = new Uint8Array(u);
    for (let i = 1; i < iters; i++) {{
      u = hmacSha256(passBytes, u);
      for (let j = 0; j < 32; j++) out[j] ^= u[j];
    }}
    return out;
  }}
  const SBOX = new Uint8Array(256);
  (() => {{
    let p = 1, q = 1;
    do {{
      p = p ^ (p << 1) ^ (p & 0x80 ? 0x11b : 0); p &= 0xff;
      q ^= q << 1; q ^= q << 2; q ^= q << 4; q ^= q & 0x80 ? 0x09 : 0; q &= 0xff;
      const x = q ^ ((q<<1)|(q>>>7)) ^ ((q<<2)|(q>>>6)) ^ ((q<<3)|(q>>>5)) ^ ((q<<4)|(q>>>4));
      SBOX[p] = (x ^ 0x63) & 0xff;
    }} while (p !== 1);
    SBOX[0] = 0x63;
  }})();
  const xtime = a => ((a << 1) ^ (a & 0x80 ? 0x1b : 0)) & 0xff;
  function aes256Expand(key) {{
    const rk = new Uint8Array(240); rk.set(key);
    let rcon = 1;
    for (let i = 32; i < 240; i += 4) {{
      let t0=rk[i-4],t1=rk[i-3],t2=rk[i-2],t3=rk[i-1];
      if (i % 32 === 0) {{
        const tt = t0; t0 = SBOX[t1] ^ rcon; t1 = SBOX[t2]; t2 = SBOX[t3]; t3 = SBOX[tt];
        rcon = xtime(rcon);
      }} else if (i % 32 === 16) {{
        t0 = SBOX[t0]; t1 = SBOX[t1]; t2 = SBOX[t2]; t3 = SBOX[t3];
      }}
      rk[i]=rk[i-32]^t0; rk[i+1]=rk[i-31]^t1; rk[i+2]=rk[i-30]^t2; rk[i+3]=rk[i-29]^t3;
    }}
    return rk;
  }}
  function aes256Block(rk, inp) {{
    const s = new Uint8Array(16);
    for (let i = 0; i < 16; i++) s[i] = inp[i] ^ rk[i];
    for (let r = 1; r <= 14; r++) {{
      for (let i = 0; i < 16; i++) s[i] = SBOX[s[i]];
      let t = s[1]; s[1]=s[5]; s[5]=s[9]; s[9]=s[13]; s[13]=t;
      t = s[2]; s[2]=s[10]; s[10]=t; t=s[6]; s[6]=s[14]; s[14]=t;
      t = s[15]; s[15]=s[11]; s[11]=s[7]; s[7]=s[3]; s[3]=t;
      if (r < 14) {{
        for (let c = 0; c < 16; c += 4) {{
          const a0=s[c],a1=s[c+1],a2=s[c+2],a3=s[c+3],xr=a0^a1^a2^a3;
          s[c]^=xr^xtime(a0^a1); s[c+1]^=xr^xtime(a1^a2);
          s[c+2]^=xr^xtime(a2^a3); s[c+3]^=xr^xtime(a3^a0);
        }}
      }}
      const o = r * 16;
      for (let i = 0; i < 16; i++) s[i] ^= rk[o + i];
    }}
    return s;
  }}
  function gfMul(x, y) {{
    const z = new Uint8Array(16), v = new Uint8Array(y);
    for (let i = 0; i < 128; i++) {{
      if ((x[i >> 3] >>> (7 - (i & 7))) & 1) for (let j = 0; j < 16; j++) z[j] ^= v[j];
      const lsb = v[15] & 1;
      for (let j = 15; j > 0; j--) v[j] = (v[j] >>> 1) | ((v[j - 1] & 1) << 7);
      v[0] >>>= 1;
      if (lsb) v[0] ^= 0xe1;
    }}
    return z;
  }}
  function ghash(H, aad, ct) {{
    let y = new Uint8Array(16);
    const feed = data => {{
      for (let o = 0; o < data.length; o += 16) {{
        for (let i = 0; i < 16 && o + i < data.length; i++) y[i] ^= data[o + i];
        y = gfMul(y, H);
      }}
    }};
    feed(aad); feed(ct);
    const lenBlk = new Uint8Array(16), dv = new DataView(lenBlk.buffer);
    const ab = aad.length * 8, cb = ct.length * 8;
    dv.setUint32(0, Math.floor(ab / 0x100000000), false); dv.setUint32(4, ab >>> 0, false);
    dv.setUint32(8, Math.floor(cb / 0x100000000), false); dv.setUint32(12, cb >>> 0, false);
    for (let i = 0; i < 16; i++) y[i] ^= lenBlk[i];
    return gfMul(y, H);
  }}
  function decryptGcm(key, nonce, aad, ctWithTag) {{
    if (ctWithTag.length < 16) throw new Error('bad ct');
    const ct = ctWithTag.subarray(0, ctWithTag.length - 16);
    const tag = ctWithTag.subarray(ctWithTag.length - 16);
    const rk = aes256Expand(key);
    const H = aes256Block(rk, new Uint8Array(16));
    const j0 = new Uint8Array(16); j0.set(nonce); j0[15] = 1;
    const s = ghash(H, aad, ct);
    const ej0 = aes256Block(rk, j0);
    let diff = 0;
    for (let i = 0; i < 16; i++) diff |= (s[i] ^ ej0[i]) ^ tag[i];
    if (diff !== 0) throw new Error('auth failed');
    const out = new Uint8Array(ct.length);
    const ctr = new Uint8Array(j0);
    const dv = new DataView(ctr.buffer);
    let c = 1;
    for (let o = 0; o < ct.length; o += 16) {{
      c = (c + 1) >>> 0;
      dv.setUint32(12, c, false);
      const ks = aes256Block(rk, ctr);
      const n = Math.min(16, ct.length - o);
      for (let i = 0; i < n; i++) out[o + i] = ct[o + i] ^ ks[i];
    }}
    return out;
  }}
  return {{ pbkdf2Sha256, decryptGcm }};
}})();

async function decryptCapsule(password, hdrBytes, ctBytes) {{
  const hdr = JSON.parse(new TextDecoder().decode(hdrBytes));
  const salt = b64ToBytes(hdr.saltB64), nonce = b64ToBytes(hdr.nonceB64);
  const iters = hdr.iterations || 100000;
  const passBytes = new TextEncoder().encode(password);
  if (window.crypto && window.crypto.subtle) {{
    const baseKey = await crypto.subtle.importKey('raw', passBytes, 'PBKDF2', false, ['deriveKey']);
    const aesKey = await crypto.subtle.deriveKey(
      {{ name: 'PBKDF2', salt, iterations: iters, hash: 'SHA-256' }},
      baseKey, {{ name: 'AES-GCM', length: 256 }}, false, ['decrypt']
    );
    const buf = await crypto.subtle.decrypt(
      {{ name: 'AES-GCM', iv: nonce, additionalData: hdrBytes }},
      aesKey, ctBytes
    );
    return {{ hdr, plain: new Uint8Array(buf) }};
  }}
  const key = PureCrypto.pbkdf2Sha256(passBytes, salt, iters);
  return {{ hdr, plain: PureCrypto.decryptGcm(key, nonce, hdrBytes, ctBytes) }};
}}

function parseBundle(plain) {{
  if (plain.length >= 8 && plain[0]===0x4d && plain[1]===0x45 && plain[2]===0x42 && plain[3]===0x31) {{
    const dv = new DataView(plain.buffer, plain.byteOffset, plain.byteLength);
    const mlen = dv.getUint32(4, false);
    const meta = JSON.parse(new TextDecoder().decode(plain.subarray(8, 8 + mlen)));
    let pos = 8 + mlen;
    return meta.files.map(f => {{
      const bytes = plain.subarray(pos, pos + f.size);
      pos += f.size;
      return {{ name: f.name, bytes }};
    }});
  }}
  return [{{ name: 'decrypted_files.zip', bytes: plain }}];
}}

function buildStoreZip(files) {{
  const crcTable = new Uint32Array(256);
  for (let i = 0; i < 256; i++) {{
    let c = i;
    for (let k = 0; k < 8; k++) c = (c & 1) ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1);
    crcTable[i] = c >>> 0;
  }}
  const crc32 = b => {{ let c = 0xffffffff; for (let i = 0; i < b.length; i++) c = crcTable[(c ^ b[i]) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; }};
  const enc = new TextEncoder(), locals = [], centrals = [];
  let offset = 0;
  for (const f of files) {{
    const nb = enc.encode(f.name), cr = crc32(f.bytes), sz = f.bytes.length;
    const lh = new Uint8Array(30 + nb.length), ldv = new DataView(lh.buffer);
    ldv.setUint32(0, 0x04034b50, true); ldv.setUint16(4, 20, true); ldv.setUint16(6, 0x0800, true);
    ldv.setUint32(14, cr, true); ldv.setUint32(18, sz, true); ldv.setUint32(22, sz, true); ldv.setUint16(26, nb.length, true);
    lh.set(nb, 30); locals.push(lh, f.bytes);
    const ch = new Uint8Array(46 + nb.length), cdv = new DataView(ch.buffer);
    cdv.setUint32(0, 0x02014b50, true); cdv.setUint16(4, 20, true); cdv.setUint16(6, 20, true); cdv.setUint16(8, 0x0800, true);
    cdv.setUint32(16, cr, true); cdv.setUint32(20, sz, true); cdv.setUint32(24, sz, true); cdv.setUint16(28, nb.length, true);
    cdv.setUint32(42, offset, true); ch.set(nb, 46); centrals.push(ch);
    offset += lh.length + sz;
  }}
  const cdSize = centrals.reduce((a, b) => a + b.length, 0);
  const eocd = new Uint8Array(22), edv = new DataView(eocd.buffer);
  edv.setUint32(0, 0x06054b50, true); edv.setUint16(8, files.length, true); edv.setUint16(10, files.length, true);
  edv.setUint32(12, cdSize, true); edv.setUint32(16, offset, true);
  return new Blob([...locals, ...centrals, eocd], {{ type: 'application/zip' }});
}}

const downloadBlob = (blob, name) => {{
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = name.split('/').pop() || name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 5000);
}};

const form = document.getElementById('unlockForm');
const pwd = document.getElementById('pwd');
const btn = document.getElementById('unlockBtn');
const status = document.getElementById('status');
const filesBox = document.getElementById('filesBox');
const fileList = document.getElementById('fileList');
const previewBox = document.getElementById('previewBox');
const dlAllBtn = document.getElementById('dlAllBtn');

document.getElementById('togglePwd').onclick = e => {{
  const show = pwd.type === 'password';
  pwd.type = show ? 'text' : 'password';
  e.target.textContent = show ? '隐藏' : '显示';
}};

form.onsubmit = async e => {{
  e.preventDefault();
  btn.disabled = true;
  status.className = 'status';
  status.textContent = '正在校验密钥并离线解密…';
  try {{
    const hdrBytes = b64ToBytes(document.getElementById('mexp-hdr').textContent);
    const ctBytes = b64ToBytes(document.getElementById('mexp-ct').textContent);
    const {{ plain }} = await decryptCapsule(pwd.value, hdrBytes, ctBytes);
    const files = parseBundle(plain);
    status.className = 'status ok';
    status.textContent = '✓ 解密校验通过，共还原 ' + files.length + ' 个文件';
    fileList.innerHTML = '';
    previewBox.style.display = 'none';
    files.forEach(f => {{
      const row = document.createElement('div');
      row.className = 'file-item';
      const info = document.createElement('div');
      info.className = 'file-info';
      const nm = document.createElement('div'); nm.className = 'file-name'; nm.textContent = f.name; nm.title = f.name;
      const sz = document.createElement('div'); sz.className = 'file-size'; sz.textContent = fmtSize(f.bytes.length);
      info.append(nm, sz);
      const ops = document.createElement('div'); ops.className = 'file-ops';
      const ext = (f.name.split('.').pop() || '').toLowerCase();
      if (['png','jpg','jpeg','gif','webp','svg'].includes(ext) || (['txt','md','json','csv','log','xml','yml','yaml','js','ts','py','rs','html','css'].includes(ext) && f.bytes.length <= 524288)) {{
        const pb = document.createElement('button'); pb.type='button'; pb.className='btn-s btn-sm'; pb.textContent='预览';
        pb.onclick = () => {{
          previewBox.innerHTML = ''; previewBox.style.display = 'block';
          if (['png','jpg','jpeg','gif','webp','svg'].includes(ext)) {{
            const mime = ext === 'svg' ? 'image/svg+xml' : 'image/' + (ext === 'jpg' ? 'jpeg' : ext);
            const img = document.createElement('img');
            img.src = URL.createObjectURL(new Blob([f.bytes], {{ type: mime }}));
            previewBox.append(img);
          }} else {{
            const pre = document.createElement('pre');
            pre.textContent = new TextDecoder().decode(f.bytes);
            previewBox.append(pre);
          }}
        }};
        ops.append(pb);
      }}
      const db = document.createElement('button'); db.type='button'; db.className='btn-p btn-sm'; db.textContent='下载';
      db.onclick = () => downloadBlob(new Blob([f.bytes]), f.name);
      ops.append(db);
      row.append(info, ops);
      fileList.append(row);
    }});
    if (files.length > 1) {{
      dlAllBtn.style.display = 'inline-block';
      dlAllBtn.onclick = () => downloadBlob(buildStoreZip(files), '{title_esc}_decrypted.zip');
    }} else {{
      dlAllBtn.style.display = 'none';
    }}
    filesBox.style.display = 'block';
  }} catch (err) {{
    status.className = 'status err';
    status.textContent = '✕ 口令错误或密信文件已被篡改，校验未通过。';
  }} finally {{
    btn.disabled = false;
  }}
}};
}})();
</script>
</body>
</html>
"#
    )
}
