<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <img src="assets/logo-light.svg" width="150" height="48" alt="phase">
  </picture>
</h1>

<p align="center">
  <b>Bilgisayarında ne yapılacağını söyle; phase ekranda yapsın, sen izle.</b><br>
  Açık kaynak; Windows, Linux ve macOS için. API anahtarı istemez: elindeki Claude, ChatGPT ya da Google aboneliğiyle çalışır.
</p>

<p align="center">
  <a href="https://github.com/twayst0/phase/actions/workflows/ci.yml"><img src="https://github.com/twayst0/phase/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/twayst0/phase/releases/latest"><img src="https://img.shields.io/github/v/release/twayst0/phase?label=s%C3%BCr%C3%BCm&color=C3653C" alt="Son sürüm"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/lisans-MIT-6E625A" alt="MIT lisansı"></a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/hero-dark.svg">
    <img src="assets/hero-light.svg" width="960" alt="Biri 'müziğimi aç ve Paper Boats'u çal' diyor. Müzik penceresi cümle bitmeden açılıyor, phase'in kendi imleci şarkıya tıklıyor. Şarkının süresi sorulunca cevap, şarkı sözü gibi akan bir yazıyla geliyor.">
  </picture>
</p>

<p align="center">
  <a href="#bir-dakikada-kurulum">Kurulum</a> ·
  <a href="#ajanını-bağla">Ajanını bağla</a> ·
  <a href="docs/PROMPTS.tr.md">Kurulumu yapay zekâna yaptır</a> ·
  <a href="docs/PRIVACY.md">Gizlilik (İngilizce)</a> ·
  <a href="README.md">English</a>
</p>

## Bir dakikada kurulum

**Windows** 10 ya da 11, 64 bit. Kurulum programı yok, Python yok, yönetici izni gerekmez. (**Linux** ve **macOS** [aşağıda](#linux-ve-macos).)

1. [**phase-windows-x64.zip**](https://github.com/twayst0/phase/releases/latest/download/phase-windows-x64.zip) dosyasını indir, kendine ait bir klasöre çıkar.
2. `phase.exe`'yi aç. Ekranın altında çubuk belirir. Exe imzalı olmadığı için Windows bir kez sorabilir: **Ek bilgi → Yine de çalıştır**. ([Önce indirdiğini doğrulamak istersen](docs/INSTALL.md#check-the-download), İngilizce.)
3. Bir şey yaz ya da `Alt+Shift+Space`'i basılı tutup konuş: *not defterini aç*, *aşağı kaydır*, *saat kaç*.

Bunlar hemen çalışır. Daha fazlası için phase'in bir ajana ihtiyacı var: **Ayarlar → Ajan**'dan aboneliğin olanı seç. Kurulu değilse kurmayı ve giriş yapmayı oradan başlatabilirsin.

`Ctrl+Shift+Space` çubuğu gösterir ve gizler. **`Esc` her şeyi durdurur.** Bilgisayar açılınca phase de açılsın istersen **Ayarlar → Genel**'den aç.

Güncellemeyi ve kaldırmayı da yapan betik ve öbür yollar: [docs/INSTALL.md](docs/INSTALL.md) (İngilizce).

### Linux ve macOS

Yeni. Şimdiye kadar GitHub'ın makinelerindeki gerçek masaüstlerinde otomatik testlerle denendi, çok kişi tarafından kullanılmadı. Çalışmayan bir şey olursa [haber ver](https://github.com/twayst0/phase/issues).

| | İndir | Sonra |
|---|---|---|
| **Ubuntu, Debian** (64 bit) | [phase-linux-x64.deb](https://github.com/twayst0/phase/releases/latest/download/phase-linux-x64.deb) | `sudo apt install ./phase-linux-x64.deb` |
| **Diğer Linux'lar** | [phase-linux-x64.tar.gz](https://github.com/twayst0/phase/releases/latest/download/phase-linux-x64.tar.gz) | çıkar, `./install.sh` (root gerekmez) |
| **macOS** 14 ya da yenisi | [phase-macos.zip](https://github.com/twayst0/phase/releases/latest/download/phase-macos.zip) | `phase.app`'i Uygulamalar'a taşı; Apple onaylı olmadığı için ilk açılışta macOS'a izin vermen gerekir |

Hangisi hangi izni ister, ne farklıdır: [docs/INSTALL.md](docs/INSTALL.md#linux) (İngilizce).

## Üç gerçek deneme

<table>
  <tr>
    <td width="33%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/demo-video-dark.svg">
        <img src="assets/demo-video-light.svg" alt="Söylenen: YouTube'da 5. bölümü aç, tam ekran yap. Sonuçlar 1,2 saniyede, tam ekran 4,3 saniyede.">
      </picture>
      <br><b>Video, tam ekran: 4,3 sn</b><br>
      Bunu phase kendi biliyor, ajan gerekmedi. Cümle daha bitmeden arama açılmaya başlamıştı.
    </td>
    <td width="33%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/demo-message-dark.svg">
        <img src="assets/demo-message-light.svg" alt="Söylenen: Instagram'ı aç, Mia'ya merhaba yaz. Ajan 5,2 saniyede başlıyor, gelen kutusu 9,9 saniyede açık, mesaj 14,8 saniyede gitti.">
      </picture>
      <br><b>Mesaj: 14,8 sn</b><br>
      Bunu ajan yaptı. Beş saniye düşündü, gelen kutusunu açtı, kişiyi bulup yazdı.
    </td>
    <td width="33%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/demo-paint-dark.svg">
        <img src="assets/demo-paint-light.svg" alt="Söylenen: Paint'te el yazısıyla phase yaz, yanına kalp çiz. Paint 3,1 saniyede açık, çizim 10,6'da başlıyor, 19,3 saniyede bitti.">
      </picture>
      <br><b>Paint'te el yazısı: 19,3 sn</b><br>
      Ajan on bir çizgiyi tek seferde planladı, phase fareyle çizdi.
    </td>
  </tr>
</table>

<sub>Süreler phase'in kendi logundan ve görseller gerçek hızında oynuyor; saat son kelimeyle başlıyor. Bunlar kayıt değil, çizim: isimler, başlıklar ve yazılan kelime değiştirildi. Tek bir Windows 10 bilgisayar, her iş bir kez, 22 ve 23 Aralık 2026; ilki phase 1'den önceki son sürümle. Ajan, hızlı bir Gemini modeliyle Antigravity CLI'dı. Senin sürelerin ajana, modele ve bağlantına göre değişir.</sub>

## Nasıl bir şey

<table>
  <tr>
    <td width="33%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/early-dark.svg">
        <img src="assets/early-light.svg" alt="İki zaman çizgisi: biri daha 'YouTube'u aç ve lofi ara' derken phase siteyi açmaya başlamış bile.">
      </picture>
      <br><b>Sen konuşurken başlar.</b><br>
      Yalnızca bir şey açan adımlar (uygulama, site, arama) cümlen bitmeden yapılır. Gönderen, yazan, kapatan her şey cümlenin sonunu bekler.
    </td>
    <td width="33%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/own-cursor-dark.svg">
        <img src="assets/own-cursor-light.svg" alt="Solda bir insan kendi faresiyle sayfa kaydırıyor, sağda phase'in kendi imleci bir listeyi işaretliyor.">
      </picture>
      <br><b>Kendi imleci var.</b><br>
      Nereye gittiğini, neye tıkladığını görürsün. Windows'ta tek fare olduğu için phase seninkini yalnızca tıklama anında ödünç alır, hemen yerine koyar.
    </td>
    <td width="33%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="assets/skills-dark.svg">
        <img src="assets/skills-light.svg" alt="Üç adımlı bir Markdown dosyası; phase adımları işaretlerken üç dosya kaydedilip yeniden adlandırılıyor.">
      </picture>
      <br><b>Ona iş öğretebilirsin.</b><br>
      Beceri dediğimiz şey kısa bir Markdown dosyası: hangi sözlerde devreye gireceği ve ne yapacağı. Uzun işler bitene ya da sen dur diyene kadar sürer.
    </td>
  </tr>
</table>

Bunların yanında: riskli adımlardan önce onay kartı, son yaptığını geri alma (*geri al*), hatırlatıcı ve zamanlayıcı, ekranda saat ve kronometre, adıyla çağırma, 40'tan fazla dilde konuşma, sesli okunan ve ekranda şarkı sözü gibi akan cevaplar.

## Model olmadan yapılanlar

Bu cümleler hiçbir dil modeline gitmez. phase bunları kendisi bilir ve hemen yapar:

| | örneğin |
|---|---|
| Uygulama, klasör, site | *Spotify'ı aç* · *indirilenleri aç* · *github.com'a gir* |
| Arama | *YouTube'da lofi ara* |
| Sayfa ve sekme | *aşağı kaydır* · *geri dön* · *yeni sekme aç* · *sekmeyi kapat* · *yakınlaştır* |
| Pencere | *pencereyi küçült* · *tam ekran yap* |
| Ses ve müzik | *sesi yüzde 30 yap* · *sesi kapat* · *sonraki şarkı* |
| Zaman | *saat kaç* · *10 dakika sonra çayı hatırlat* · *kronometre başlat* · *saati göster* |
| Ufak tefek | *145 çarpı 12* · *ekran görüntüsü al* · *geri al* |
| YouTube, Spotify, Discord | bir kanala girip son videosunu açmak, şarkı çalmak, birine yazmak |
| Notların | *şunu aklında tut: kardeşimin doğum günü 14 Mayıs* · *bunu notlarıma ekle* · *notlarımda makarna ara* |

Kendi komutlarını **Ayarlar → Komutlar**'a eklersin: ilkini deyince phase ikincisini yapar.

Hazır söyleyişlerin çoğu Türkçe; İngilizcede en sık kullanılanlar var, öbür dillerde neredeyse yok. phase'in tanımadığı cümle ajanına gider.

## Ajanını bağla

İki yolu var, ikisini birlikte de kullanabilirsin.

**phase ajanı başlatır.** Çubuktan seçersin. phase, aboneliğinin komut satırı aracını arka planda çalıştırır, ona kendi araçlarını ve talimatlarını verir.

| Ajan | Aboneliğin | Kurulu değilse |
|---|---|---|
| Antigravity CLI | Google | Ayarlar → Ajan → Kur |
| Claude Code | Claude | Ayarlar → Ajan → Kur |
| Codex | ChatGPT | Ayarlar → Ajan → Kur |
| Gemini CLI | API anahtarı ya da şirket hesabı | `npm install -g @google/gemini-cli` |

**Ajanın phase'i başlatır.** phase stdio üzerinden çalışan bir MCP sunucusudur; yani her MCP istemcisi bilgisayarını onun üzerinden kullanabilir:

```
phase-cli connect                       hangi istemciler var, hangileri bağlı
phase-cli connect claude-code --write   birini bağla (yedek alır, öbür sunuculara dokunmaz)
```

Tanıdığı istemciler: `antigravity`, `claude-desktop`, `claude-code`, `cursor`, `gemini-cli`, `codex`, `vscode`. Başka bir istemci için eklenecek satırlar:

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

Her istemci için adım adım anlatım, denetleme ve sık görülen hatalar: [docs/CONNECT.tr.md](docs/CONNECT.tr.md). Kurulumu yapay zekâna bırakmak istersen yapıştırmalık istemler: [docs/PROMPTS.tr.md](docs/PROMPTS.tr.md).

Ajanın eline geçen araçlar: `observe`, `act`, `find`, `screenshot`, `windows`, `highlight`, `status`, `recall`, `remember`.

## İkinci beyin

phase'e bir şeyi bir kez söyle, onunla kullandığın bütün ajanlar bilsin:

- *şunu aklında tut: kardeşimin doğum günü 14 Mayıs*
- *bundan sonra hep kısa cevap ver*
- *bunu notlarıma ekle*: seçtiğin yazı, hangi sayfadan olduğuyla birlikte
- *kardeşim hakkında ne biliyorsun*

Hepsi düz Markdown dosyalarından oluşan bir klasörde durur. **Ayarlar → İkinci beyin**'den **Obsidian kasanı** bağlarsan phase kendi notlarında yazanı da bulur; yalnızca kendi açtığı alt klasöre yazar. Claude Code, Codex, Gemini CLI ve öbürleri MCP üzerinden `recall` ve `remember` araçlarıyla aynı hafızayı paylaşır. Notları gizli tutabilir ya da ajanlara tamamen kapatabilirsin: [docs/SECOND-BRAIN.md](docs/SECOND-BRAIN.md) (İngilizce).

## Beceriler

```markdown
---
name: faturalar
title: Ayın faturaları
when: fatura, faturalar, ay sonu
---
1. Dosya Gezgini'nde İndirilenler'i aç, "fatura" diye ara.
2. Bu ayın PDF'lerini Belgeler\Faturalar klasörüne taşı.
3. Her birine tarihini ad olarak ver, örneğin 2026-11-03.pdf.
Bir dosyanın üstüne yazmadan önce sor.
```

`%APPDATA%\phase\skills\faturalar.md` olarak kaydet. Bir dahaki sefere cümlende `when`'den sonraki sözlerden biri geçince ajan bu talimatı da alır. Ayrıntısı: [docs/SKILLS.md](docs/SKILLS.md) (İngilizce).

## Nasıl çalışır

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/how-it-works-dark.svg">
    <img src="assets/how-it-works-light.svg" width="960" alt="Cümle ya basit işleri hemen yapan phase'e ya da ekrana bakıp hamle yapan, yeniden bakıp yeniden hamle yapan ajanına gider.">
  </picture>
</p>

phase ekranı bir ekran okuyucu gibi okur (UI Automation). Uygulama kendini göstermiyorsa resimdeki yazıyı okur (OCR). Ajana numaralı bir liste ve bir ekran görüntüsü verir; ajan da yapılacak adımları topluca gönderir. phase adımları yapar, ekranın durulmasını bekler, yeni görünümü aynı cevapta geri verir. Adımlar arasındaki beklemenin çoğu böylece ortadan kalkar.

Rust ile yazıldı; çubuğun kendisi küçük bir Svelte sayfası. Kodun içinde gezinti: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) (İngilizce).

## Gizlilik ve güvenlik

phase'in sunucusu, hesabı ve kullanım takibi yok. Ama bazı parçaları dışarıdaki hizmetleri kullanır, bunları bil:

- **Ajan ekranını görür.** Ekrandaki öğeler ve ekran görüntüleri, seçtiğin ajanın sağlayıcısına gider; onunla olan aboneliğinin koşulları geçerlidir. phase'in kendi yaptığı cümleler oraya gitmez.
- **Sesin Google'a** (Chrome üzerinden) ya da Microsoft'a (Edge üzerinden) gider, çünkü konuşmayı en iyi onlar tanıyor. Tanıma bilgisayarında kalsın istersen: **Ayarlar → Ses → Çevrimdışı** (bir kerelik, yaklaşık 200 MB indirme).
- **Sesli okunan cevaplar** Microsoft'un çevrimiçi sesiyle okunur. *Bilgisayarın sesi* seçeneği sisteminin kendi sesini kullanır, dışarı hiçbir şey gitmez.

phase *Gönder*, *Sil*, *Öde*, *Yayınla* gibi bir düğmeye basmadan, bir şeyi kalıcı silmeden ya da parola alanına yazmadan önce kart gösterir ve seni bekler. **Enter ile giden sohbet mesajında kart çıkmaz**: mesaj yazmasını istersen gönderir. Parola yöneticilerinde ve kripto cüzdanlarında hiç çalışmaz. Yine de ajan bir dil modeli: ekranı yanlış okuyabilir, oradaki bir yazıya kanabilir. Önemli işlerde başında dur.

Hepsi, açık açık: [docs/PRIVACY.md](docs/PRIVACY.md) · [SECURITY.md](SECURITY.md) (İngilizce)

## Sınırları

- Birden çok ekranda phase aynı anda tek bir ekranı görür: öndeki pencerenin olduğu ekranı ya da ajanın istediğini. Wayland oturumunda yalnızca ana ekranı görür.
- Linux ve macOS yeni. Wayland masaüstlerinde phase, masaüstünün izin verdiği kadarını yapabilir: [nerede ne çalışır](docs/INSTALL.md#wayland) (İngilizce).
- Ajan her turda ilk sözünden önce yaklaşık iki saniye düşünür. Çok adımlı, tanıdık olmayan bir iş bu yüzden hazır bildiklerinden çok daha yavaştır.
- Bazı tarayıcılar ve oyunların çoğu sayfalarını UI Automation'a göstermez. phase onları OCR ile okur; sözcüklerde iyidir, çok küçük ya da süslü yazılarda zorlanır.
- YouTube, Spotify ve Discord'daki hazır yollar Türkçe cümleleri anlar ve uygulamanın Türkçe ya da İngilizce olmasını bekler.
- Yönetici olarak çalışan pencereler ancak phase de yönetici olarak çalışıyorsa kullanılabilir.

Çalışmayan bir şey mi var? [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md) (İngilizce)

## Kendin derle

Visual Studio C++ derleme araçlarıyla birlikte [Rust](https://rustup.rs), arayüz için de Node.js 20.19 ya da yenisi gerekir.

```
git clone https://github.com/twayst0/phase
cd phase/ui-src
npm install
npx vite build
cd ..
cargo build --release -p phase-app
target\release\phase-cli selftest
```

Testler, Linux'tan derleme ve klasör düzeni: [CONTRIBUTING.md](CONTRIBUTING.md) (İngilizce).

## Katkı

Başlamak için iyi işler: eksik kalan söyleyişler, işine yarayan bir beceri, phase'in takıldığı bir uygulama. Hataları düzeltmenin en kolay yolu, söylediğin cümlenin aynısı ve `phase-cli doctor` çıktısı. Kayıt açarken Türkçe yazabilirsin.

## İletişim

Soru, fikir ya da sadece bir selam için: **hello.tways@gmail.com**. Hatalar için [GitHub'da kayıt açmak](https://github.com/twayst0/phase/issues) daha hızlı; güvenlik sorunları için [SECURITY.md](SECURITY.md) dosyasına bak.

## Lisans

[MIT](LICENSE), © 2026 twayst0. Kullan, değiştir, paylaş; telif ve lisans notunu koru. phase; Anthropic, Google, OpenAI, Microsoft ya da içinde çalıştığı uygulamaların yapımcıları tarafından yapılmadı ve onaylanmadı. Adlar sahiplerinindir.
