# Ajanını bağla

*English: [CONNECT.md](CONNECT.md)*

phase, stdio üzerinden çalışan bir MCP sunucusudur. Bağladığın istemci phase aracılığıyla ekranını görebilir, fareni ve klavyeni kullanabilir. Yalnızca buna güvendiğin programları bağla.

Eklenecek kayıt her yerde aynıdır: komut `phase.exe`'nin tam yolu, tek argüman `mcp`. Anahtar, adres ya da parola yok.

Biçimler **23 Aralık 2026**'da, her bölümün altında bağlantısı verilen resmi belgelerden denetlendi. İstemciler değişiyor; eskimiş bir şey görürsen [haber ver](https://github.com/twayst0/phase/issues).

| İstemci | `phase-cli connect …` | Windows'ta ayar dosyası |
|---|---|---|
| [Claude Code](#claude-code) | `claude-code` | `%USERPROFILE%\.claude.json` |
| [Claude Desktop](#claude-desktop) | `claude-desktop` | `%APPDATA%\Claude\claude_desktop_config.json` ([mağaza sürümünde başka yerde](#claude-desktop)) |
| [Antigravity](#antigravity-uygulama-ide-ve-cli) (uygulama, IDE, CLI) | `antigravity` | `%USERPROFILE%\.gemini\config\mcp_config.json` |
| [Codex](#codex) | `codex` | `%USERPROFILE%\.codex\config.toml` |
| [Cursor / Grok Build](#cursor--grok-build) | `cursor` | `%USERPROFILE%\.cursor\mcp.json` |
| [VS Code / Copilot](#vs-code--github-copilot) | `vscode` | `%APPDATA%\Code\User\mcp.json` ve `%USERPROFILE%\.copilot\mcp-config.json` |
| [Gemini CLI](#gemini-cli) | `gemini-cli` | `%USERPROFILE%\.gemini\settings.json` |
| [Windsurf / Devin Desktop](#windsurf--devin-desktop) | elle | `%APPDATA%\devin\mcp_config.json` |
| [Zed](#zed) | elle | Zed'in `settings.json` dosyası |
| [Cline](#cline) | elle | `cline_mcp_settings.json` |
| [OpenCode](#opencode) | elle | `%USERPROFILE%\.config\opencode\opencode.json` |

- [Kısa yol](#kısa-yol)
- [Bağlandı mı?](#bağlandı-mı)
- [Başka bir istemci](#başka-bir-istemci)
- [Sık görülen hatalar](#sık-görülen-hatalar)

## Kısa yol

```powershell
cd "$env:LOCALAPPDATA\Programs\phase"      # phase.exe neredeyse orası
.\phase-cli connect                        # istemcileri listeler; onay işareti "bağlı" demek
.\phase-cli connect claude-code            # yalnızca ne yazacağını gösterir
.\phase-cli connect claude-code --write    # yazar
```

`--write`

- önce ayar dosyasının bir kopyasını alır (`….bak-<tarih ve saat>`, aynı klasörde),
- yalnızca `phase` kaydını ekler ya da değiştirir; öbür sunucular olduğu gibi kalır,
- okuyamadığı dosyaya dokunmaz, elle eklenecek satırları gösterir.

Dosyada yorum satırları varsa sonrasında olmazlar, çünkü dosya baştan yazılır. Kopyada dururlar.

Aynısını çubuktan da yapabilirsin: **Ayarlar → Ajan → Diğer uygulamalar (MCP istemcileri)**.

Aşağıdaki örneklerde `C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe` senin yolunun yerine duruyor. JSON'da ve TOML'un çift tırnaklı metinlerinde her ters bölü iki kez yazılır.

## Bağlandı mı?

1. İstemciyi yeniden başlat ya da MCP sunucularını yenile. Çoğu, ayarı yalnızca açılışta okur.
2. Sunucu listesinde `phase` ve dokuz aracı görünür: `observe`, `act`, `find`, `screenshot`, `windows`, `highlight`, `status`, `recall`, `remember`.
3. Ona şunu sor: *phase'in `status` aracını, sonra `observe` aracını kullan ve öndeki pencerenin hangisi olduğunu söyle. Hiçbir şeye tıklama.*

Bu çalışıyorsa hepsi çalışıyordur. phase kapalıysa kendiliğinden açılır; ilk çağrı birkaç saniye uzun sürer.

İstemci olmadan aynısını `phase-cli selftest --real` yapar; yalnızca bakar, bir şeye dokunmaz.

---

## Claude Code

```powershell
.\phase-cli connect claude-code --write
```

Ya da Claude Code'un kendi komutuyla:

```powershell
claude mcp add --scope user --transport stdio phase -- "C:\Users\SEN\AppData\Local\Programs\phase\phase.exe" mcp
```

`--scope user` onu bütün projelerinde kullanılabilir yapar. Yazmazsan kayıt yalnızca içinde bulunduğun klasör için geçerli olur.

`%USERPROFILE%\.claude.json` içinde şöyle görünür:

```json
{
  "mcpServers": {
    "phase": {
      "type": "stdio",
      "command": "C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"]
    }
  }
}
```

Bu dosyada MCP sunucularından çok daha fazlası var. Elle değiştireceksen Claude Code kapalıyken yap.

**Denetle:** `claude mcp get phase` ya da oturumda `/mcp`.

**İzin:** Claude Code her yeni araçtan önce sorar. phase'in bütün araçlarına izin vermek için `%USERPROFILE%\.claude\settings.json` içinde `permissions.allow` listesine `"mcp__phase__*"` ekle. phase'in kendi onay kartları yine çıkar.

**Kaldır:** `claude mcp remove --scope user phase`

**Sık görülen hatalar**

- *WSL'de çalışıyor.* WSL'deki Claude Code bir Linux programıdır. Yolu WSL'in gördüğü gibi ver: `/mnt/c/Users/SEN/AppData/Local/Programs/phase/phase.exe`.
- *Yalnızca bir projede bağlı.* `--scope user` olmadan eklenmiş. Orada kaldırıp yeniden ekle.
- *Uzun bir cevap kesildi ya da dosyaya kaydedildi.* `MAX_MCP_OUTPUT_TOKENS` değerini yükselt ya da `observe`'u `"mode": "text"` ile iste.

Kaynak: [code.claude.com/docs/en/mcp](https://code.claude.com/docs/en/mcp)

## Claude Desktop

```powershell
.\phase-cli connect claude-desktop --write
```

Elle: Claude Desktop → **Settings → Developer → Edit Config**, sonra:

```json
{
  "mcpServers": {
    "phase": {
      "command": "C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"]
    }
  }
}
```

Claude Desktop'tan tamamen çık, saatin yanındaki simgesinden de; sonra yeniden aç.

**Hangi dosya?** Claude Desktop'ın nasıl kurulduğuna göre iki yer var:

| Nasıl kuruldu | Dosya |
|---|---|
| `.exe` kurucusu | `%APPDATA%\Claude\claude_desktop_config.json` |
| Microsoft Store, WinGet, MSIX | `%LOCALAPPDATA%\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Roaming\Claude\claude_desktop_config.json` |

`phase-cli` birincisine yazar. phase Claude'da görünmüyorsa ikinci klasör var mı bak, varsa aynı kaydı oraya da koy.

**Denetle:** yazı alanının altındaki **+** → **Connectors**. Listede phase olmalı.

**Günlükler:** `mcp.log` ve `mcp-server-phase.log`; `%APPDATA%\Claude\logs` ya da `%LOCALAPPDATA%\Claude\logs` içinde.

**Kaldır:** dosyadan `"phase"` kaydını sil, Claude Desktop'ı yeniden aç.

**Sık görülen hatalar**

- *Hiçbir şey değişmiyor.* Pencere kapandı ama Claude saatin yanında çalışmaya devam ediyordu. Ya da iki dosyadan yanlış olanı değiştirildi.
- *Uygulama ayarın geçersiz olduğunu söylüyor.* Fazladan bir virgül ya da tek ters bölü. Dosyayı bir JSON denetleyicisine yapıştır; phase'in kaydında gizli bir şey yok ama öbürlerinde olabilir.

Kaynaklar: [modelcontextprotocol.io](https://modelcontextprotocol.io/docs/develop/connect-local-servers), [iki klasör üzerine](https://github.com/anthropics/claude-code/issues/26073)

## Antigravity (uygulama, IDE ve CLI)

```powershell
.\phase-cli connect antigravity --write
```

Üçü de aynı dosyayı okur, `%USERPROFILE%\.gemini\config\mcp_config.json`:

```json
{
  "mcpServers": {
    "phase": {
      "command": "C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"]
    }
  }
}
```

CLI'ın kendi komutuyla:

```powershell
agy mcp add phase "C:\Users\SEN\AppData\Local\Programs\phase\phase.exe" mcp
```

IDE'de: ajan panelinin üstündeki **…** → **MCP Servers → Manage MCP Servers → View raw config**.

Bir projenin kendi dosyası da olabilir: `.agents\mcp_config.json`. phase bir projeyle değil bilgisayarınla ilgili olduğundan genel dosyaya yakışır.

**Denetle**

- Uygulama: **Settings → Customizations → Installed MCP Servers → Refresh**
- IDE: **Antigravity User Settings → Customizations → Installed MCP Servers → Refresh**
- CLI: `agy`'yi başlat, `/mcp` yaz. Ya da `agy mcp list`.

Bir araç ilk kez kullanılırken Antigravity izin ister.

**Kaldır:** `agy mcp remove phase` ya da kaydı sil.

**Sık görülen hatalar**

- *phase görünmüyor.* Eski anlatımlar `%USERPROFILE%\.gemini\antigravity\mcp_config.json` der. Geçerli dosya yukarıdakidir.
- *Bir araç çağrısı üç dakika sonra kesiliyor.* Antigravity'nin sınırı budur. Daha uzunu gerekiyorsa kayda `"timeoutSeconds": 600` ekle.

**Antigravity CLI'ı phase başlatıyorsa** (çubuktan seçtiysen) bu kayda gerek yok; phase araçlarını ona kendisi verir.

Kaynaklar: [antigravity.google/docs/mcp](https://antigravity.google/docs/mcp?tab=ide), [CLI](https://www.antigravity.google/docs/cli/mcp)

## Codex

```powershell
.\phase-cli connect codex --write
```

Ya da Codex'in kendi komutuyla:

```powershell
codex mcp add phase -- "C:\Users\SEN\AppData\Local\Programs\phase\phase.exe" mcp
```

`%USERPROFILE%\.codex\config.toml` içinde (ya da `CODEX_HOME`'un gösterdiği klasörde):

```toml
[mcp_servers.phase]
command = "C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe"
args = ["mcp"]
startup_timeout_sec = 30
tool_timeout_sec = 300
```

İki süreyi yazmaya değer: Codex bir sunucunun açılması için 10, bir araç için 60 saniye bekler. Oysa phase'in önce penceresini açması ya da onay kartına vereceğin cevabı beklemesi gerekebilir. `codex mcp add` bunları yazmaz, `phase-cli` yazar.

CLI, IDE eklentisi ve ChatGPT masaüstü uygulaması bu dosyayı paylaşır.

**Denetle:** `codex mcp list` ya da oturumda `/mcp`.

**Kaldır:** `codex mcp remove phase` ya da `[mcp_servers.phase]` bölümünü bir sonraki `[`'e kadar sil.

**Sık görülen hatalar**

- *"invalid escape sequence"*: çift tırnaklı metinde tek ters bölü var. İkiye katla ya da tek tırnak kullan: `command = 'C:\Users\SEN\…\phase.exe'`.
- *Yalnızca bir projede çalışıyor.* Projedeki `.codex\config.toml` orada geçerlidir. phase kullanıcı klasöründekine yakışır.

Kaynak: [learn.chatgpt.com/docs/extend/mcp](https://learn.chatgpt.com/docs/extend/mcp)

## Cursor / Grok Build

Cursor'ın adı Kasım 2026 sonundan beri Grok Build. Dosya eski yerinde kaldı.

```powershell
.\phase-cli connect cursor --write
```

`%USERPROFILE%\.cursor\mcp.json`:

```json
{
  "mcpServers": {
    "phase": {
      "type": "stdio",
      "command": "C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"]
    }
  }
}
```

Belgeler `type` alanını zorunlu sayıyor ama kendi örneklerinde yazmıyor. `phase-cli` de yazmaz; sunucu kabul edilmezse ekle.

**Denetle:** kenar çubuğundaki **Customize** her sunucuyu bir anahtarla gösterir. Çıktısı `Ctrl+Shift+U` → **MCP Logs** altında.

**Kaldır:** `"phase"` kaydını sil.

**Sık görülen hatalar**

- *Düzenleyicide çalışıyor, bulut ajanında çalışmıyor.* Bulut ajanları başka bir bilgisayarda çalışır, senin ekranını hiçbir zaman kullanamaz.
- *Yalnızca bir projede çalışıyor.* Kayıt, kullanıcı klasöründe değil projedeki `.cursor\mcp.json` içinde.

Kaynak: [docs.grok.com](https://docs.grok.com/build/agents-window/mcp) (cursor.com/docs oraya yönlendiriyor)

## VS Code / GitHub Copilot

VS Code'da iki tür ajan oturumu var, her birinin dosyası ayrı. Hangisini kullanıyorsan onu, istersen ikisini de doldur.

**Copilot oturumları** (güncel olan), Copilot CLI gibi `%USERPROFILE%\.copilot\mcp-config.json` dosyasını okur. `phase-cli` bu dosyayı henüz yazmıyor, elle ekle:

```json
{
  "mcpServers": {
    "phase": {
      "type": "stdio",
      "command": "C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"],
      "tools": ["*"]
    }
  }
}
```

Ya da VS Code içinden: `Ctrl+Shift+P` → **Chat: Open Customizations → MCP Servers → + → Command (stdio)**; aşağıdaki komutu gir, kimlik olarak `phase` yaz, sonra **Global → Copilot Global**.

```
"C:\Users\SEN\AppData\Local\Programs\phase\phase.exe" mcp
```

**Yerel oturumlar** (eski olan; Microsoft Şubat 2027'de kaldıracak) profilindeki `mcp.json`'u okur. `phase-cli connect vscode --write` bunu doldurur: `%APPDATA%\Code\User\mcp.json`. Burada dıştaki sözcük `mcpServers` değil `servers`:

```json
{
  "servers": {
    "phase": {
      "type": "stdio",
      "command": "C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"]
    }
  }
}
```

Aynısı tek satırda, PowerShell 7'den:

```powershell
code --add-mcp '{"name":"phase","type":"stdio","command":"C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe","args":["mcp"]}'
```

Windows PowerShell 5.1 böyle bir satırın içindeki tırnakları düşürür; orada `phase-cli` kullan ya da dosyayı düzenle.

**Denetle:** `Ctrl+Shift+P` → **MCP: List Servers → phase → Show Output**. VS Code sunucuya güvenip güvenmediğini bir kez sorar.

**Kaldır:** **MCP: List Servers → phase** ya da kaydı dosyadan sil.

**Sık görülen hatalar**

- *phase listede var ama ajan kullanmıyor.* Oturum bir Copilot oturumu, kayıt ise yalnızca `mcp.json`'da. Yukarıya bak.
- *VS Code Insiders ya da VSCodium kullanıyorsun.* Klasörleri `%APPDATA%\Code - Insiders\User` ve `%APPDATA%\VSCodium\User`.
- *Pencere WSL'e, SSH'e ya da bir kapsayıcıya bağlı.* Sunucu Windows'ta çalışmalı; kaydı uzak tarafın değil kendi kullanıcı ayarına koy.

Kaynaklar: [ayar başvurusu](https://code.visualstudio.com/docs/agents/reference/mcp-configuration), [sunucuları yönetmek](https://code.visualstudio.com/docs/agents/run/manage-mcp-servers)

## Gemini CLI

Gemini CLI 18 Haziran 2026'dan beri kişisel Google hesaplarıyla giriş yapmıyor. Kişisel hesabın varsa [Antigravity CLI](#antigravity-uygulama-ide-ve-cli) kullan. API anahtarın ya da şirket lisansın varsa:

```powershell
.\phase-cli connect gemini-cli --write
```

Ya da:

```powershell
gemini mcp add --scope user phase "C:\Users\SEN\AppData\Local\Programs\phase\phase.exe" mcp
```

`%USERPROFILE%\.gemini\settings.json`:

```json
{
  "mcpServers": {
    "phase": {
      "command": "C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"],
      "timeout": 600000
    }
  }
}
```

`"trust": true` Gemini'nin her araçtan önceki sorusunu kaldırır. Ne yaptığından emin olana kadar yazma.

**Denetle:** `gemini mcp list` ya da oturumda `/mcp`.

**Kaldır:** `gemini mcp remove --scope user phase`

**Sık görülen hata:** *Yalnızca bir klasörde çalışıyor.* `gemini mcp add`, `--scope user` yazılmazsa projeye yazar.

Kaynak: [geminicli.com](https://geminicli.com/docs/tools/mcp-server.md)

## Windsurf / Devin Desktop

Windsurf'ün belgeleri artık Devin'de, dosya da oraya taşındı. `%APPDATA%\devin\mcp_config.json`:

```json
{
  "mcpServers": {
    "phase": {
      "command": "C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"]
    }
  }
}
```

Doğru dosyaya en sağlam yol uygulamanın kendisi: Cascade'in MCP menüsünde **Open MCP config file** ya da **Customize → MCPs → This computer**.

**Denetle:** aynı liste, **Refresh**'ten sonra.

**Kaldır:** kaydı sil, yenile.

**Sık görülen hata:** *`%USERPROFILE%\.codeium\windsurf\mcp_config.json` değiştirildi, bir şey olmadı.* Eski anlatımlar bu dosyayı söyler. Dosyayı uygulamadan aç.

Kaynaklar: [docs.devin.ai](https://docs.devin.ai/desktop/cascade/mcp.md), [dosya yolları](https://docs.devin.ai/windsurf/plugins/cascade/mcp.md)

## Zed

**Settings → AI → MCP Servers → Add Server → Add Local Server** ya da `Ctrl+Shift+P` → **zed: open settings file**:

```json
{
  "context_servers": {
    "phase": {
      "command": "C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"],
      "env": {}
    }
  }
}
```

**Denetle:** aynı listede `phase`'in yanında yeşil nokta, üzerine gelince "Server is active".

**İzin:** Zed her araçtan önce sorar. `agent.tool_permissions` bunu değiştirir; tek bir araç için anahtar `mcp:phase:observe` biçimindedir.

**Kaldır:** kaydı sil.

**Sık görülen hata:** *Sunucu yok sayılıyor.* Zed'de dıştaki sözcük `mcpServers` değil `context_servers`.

Kaynak: [zed.dev/docs/ai/mcp](https://zed.dev/docs/ai/mcp.md)

## Cline

Cline panelinde: **MCP Servers** simgesi → **Configure → Configure MCP Servers**. Doğru dosyayı bu açar:

- VS Code eklentisi: `%APPDATA%\Code\User\globalStorage\saoudrizwan.claude-dev\settings\cline_mcp_settings.json`
- CLI: `%USERPROFILE%\.cline\data\settings\cline_mcp_settings.json`

```json
{
  "mcpServers": {
    "phase": {
      "command": "C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe",
      "args": ["mcp"],
      "disabled": false,
      "autoApprove": ["observe", "find", "windows", "status"]
    }
  }
}
```

`autoApprove`, sormadan çalışacak araçların listesidir. Bu dördü yalnızca bakar. `act`'i eklememen daha iyi.

**Denetle:** aynı **Configure** sekmesi `phase`'i ve araçlarını gösterir.

**Kaldır:** sunucunun yanındaki çöp kutusu ya da kaydı sil.

**Sık görülen hata:** *Dosyayı değiştirdim, araçlar gelmedi.* O listede sunucuyu kapatıp aç.

Kaynaklar: [docs.cline.bot](https://docs.cline.bot/mcp/adding-and-configuring-servers.md), [VS Code'daki yol](https://docs.ionos.com/cloud/ai/mcp-server/connect-to-an-ai-client/cline)

## OpenCode

```powershell
opencode mcp add phase --global -- "C:\Users\SEN\AppData\Local\Programs\phase\phase.exe" mcp
```

Güncel sürüm `%USERPROFILE%\.config\opencode\opencode.json` (ya da `.jsonc`) içine şunu yazar:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "servers": {
      "phase": {
        "type": "local",
        "command": ["C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe", "mcp"]
      }
    }
  }
}
```

1. sürümde arada `servers` yoktur:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "phase": {
      "type": "local",
      "command": ["C:\\Users\\SEN\\AppData\\Local\\Programs\\phase\\phase.exe", "mcp"],
      "enabled": true
    }
  }
}
```

**Denetle:** `opencode mcp list`

**Kaldır:** kaydı sil.

**Sık görülen hata:** *"command" kabul edilmiyor.* OpenCode, `command` ve `args` yerine programla argümanlarını tek listede ister.

Kaynaklar: [güncel](https://opencode.ai/docs/mcp-servers.md), [1. sürüm](https://opencode.ai/v1/docs/mcp-servers.md)

---

## Başka bir istemci

Yerel MCP sunucusu başlatabilen her istemci olur. Gerekenler:

- **Taşıma:** stdio
- **Komut:** `phase.exe`'nin tam yolu. `phase-cli.exe` değil; o, terminaldeki insanlar için
- **Argüman:** `mcp`
- **Bir araç için süre:** en az 60 saniye, 300 daha iyi
- **Çalışma klasörü, ortam değişkenleri:** özel bir şey gerekmez

phase, yönettiği bilgisayarda çalışmalıdır. Buluttaki, kapsayıcıdaki ya da başka bir bilgisayardaki istemci onu kullanamaz.

## Sık görülen hatalar

| Gördüğün | Neden, ne yapmalı |
|---|---|
| "spawn … ENOENT", "file not found" | Yol yanlış. `Test-Path "C:\…\phase.exe"` `True` demeli. Tam yolu yaz; ayar dosyalarının çoğu `%LOCALAPPDATA%`'yı açmaz. |
| "Unexpected token", "invalid JSON" | Son kaydın ardında virgül, iki kaydın arasında eksik virgül ya da tek ters bölü. |
| Sunucu açılıp hemen kapanıyor | `phase-cli selftest` neyin eksik olduğunu söyler. Sonra `%LOCALAPPDATA%\phase\logs\mcp.log`'un son satırlarına bak. |
| İlk çağrıda zaman aşımı | phase'in açılması gerekti. Yeniden dene. Hep oluyorsa istemcinin açılış süresini 30 saniyeye çıkar ya da phase Windows'la birlikte açılsın. |
| Ortada zaman aşımı | Bir onay kartı cevabını bekliyordu. Ekrana bak. |
| Araçlar var ama tıklamalar bir şey yapmıyor | Pencere yönetici olarak çalışıyor. [Sorun giderme](TROUBLESHOOTING.md#it-does-nothing-in-one-certain-window) (İngilizce). |
| "The user stopped" | `Esc`'e basıldı. Ajan devam etmeden önce sana sormalı. |
| phase taşınana kadar çalışıyordu | Kayıtta eski yol var. Yeni klasörde `phase-cli connect <istemci> --write` çalıştır. |
| İki istemci birbirine karışıyor | Tek ekran var. Sırayla çalışsınlar. |

Hâlâ olmuyor mu? [PROMPTS.tr.md](PROMPTS.tr.md#d-çalışmayan-bir-bağlantıyı-düzelt) içinde, nedeni ajanına aratan bir istem var.
