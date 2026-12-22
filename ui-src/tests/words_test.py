#!/usr/bin/env python3
"""v1.4: what a spoken sentence means while phase works (sentences from the user's own log)."""
import sys, threading, http.server, functools
from pathlib import Path
from playwright.sync_api import sync_playwright

UI = (Path(__file__).resolve().parent.parent.parent / "ui").resolve()
STOP = ["dur", "tam bunu boş ver Dur bir dakika dur dur", "durur musun kendini", "kanka hadi dur", "tamam bu kadar", "boş ver", "neyse boş ver kanka", "bunu iptal et", "iptal",
        "bir dakika dur ya", "vazgeçtim", "hayır dur orası değil", "dur dur dur dur", "tamam dur artık yeter"]
NOT_STOP = ["boş ver onu Discord'u aç", "videoyu durdur", "siparişi iptal et", "sesi kes", "müziği durdur", "youtube'a gir", "üyeliğimi iptal et", "durum çubuğunu göster",
            "dur onun yerine instagrama gir", "bu kadarını kopyala"]
PUSH = ["hadi bakalım", "çok bekledim Be Kanka hızlı ol", "hadi", "kanka hızlı ol", "kanka", "ne oldu kanka hadi", "hızlı olur musun", "hadi kanka bekliyorum", "devam et", "bitti mi"]
NOT_PUSH = ["bunu yap", "hadi youtube'u aç", "ne", "mesaj at", "bir daha yaz", "şunu sil"]
DONE = ["aşağı", "geri", "biraz daha aşağı", "saat kaç", "tam ekran", "sayfayı yenile", "145 çarpı 12 kaç", "Discord'u aç"]
WAIT = ["bana bir bilim kurgu filmi", "Volkan'a", "youtube'dan"]
# v1.5: these went to the agent ("Kendimi kapatma yetkim yok")
DEAF = ["tamam kendini de kapatabilirsin görüşürüz", "tamam mı Kendini kapat kapat Defol git", "kendini kapat", "kapan", "kanka kendini kapatır mısın artık", "beni dinleme artık",
        "hadi görüşürüz", "tamam kanka görüşürüz teşekkürler", "iyi geceler", "defol git", "mikrofonu da kapat", "sesli komutu kapat", "kapattı Kendini kapat demiştim sana ben", "stop listening"]
NOT_DEAF = ["Discord'u kapat", "Volkan'a görüşürüz yaz", "Ayşe'ye iyi geceler mesajı at", "kendini kapatmadan önce Discord'u aç", "bilgisayarı kapat", "bütün pencereleri kapat",
            "şu sekmeyi kapat", "beni takip edenleri göster", "phase'in kendi penceresini büyüt"]
PARTS = ["masaüstünden arama butonuna tıkla cmd yaz", "cmd'yi açıp klasöre gir", "şu soldaki klasörün içindeki bütün resimleri seçip taşı", "Discord'u aç sonra Volkan'a yaz"]
NOT_PARTS = ["Discord'u aç", "sesi kapat", "YouTube'da lofi ara"]
CORRECTS = ["yok onu değil", "hayır YouTube'dan aç", "aslında Spotify'dan çal", "dur öyle değil", "Chrome'u aç onun yerine"]
NOT_CORRECTS = ["Bilgisayarım'a gir", "sonra da kaydet", "yokuş yukarı yaz"]
# (what the recognizer wrote, the name in the settings, the rest; None = not called)
CALLED = [("hey phase", "phase", ""), ("hey feyz YouTube'u aç", "phase", "YouTube'u aç"), ("Hey Faz", "phase", ""), ("hey face, saat kaç", "phase", "saat kaç"), ("ey fes", "phase", ""),
          ("hay feyz", "phase", ""), ("tamam hey phase müziği durdur", "phase", "müziği durdur"), ("hey fays", "phase", ""), ("heyfeyz", "phase", ""),
          ("hey bilgisayar", "bilgisayar", ""), ("hey bilgi sayar discordu aç", "bilgisayar", "discordu aç"), ("hey carvis", "jarvis", ""), ("hey jarvis aç şunu", "jarvis", "aç şunu"),
          ("hey reis naber", "reis", "naber"), ("hey hey phase", "phase", ""),
          ("phase nedir", "phase", None), ("hey kanka nasılsın", "phase", None), ("hey", "phase", None), ("dün akşam arkadaşım bana hey phase dedi", "phase", None),
          ("hey fatma", "phase", None), ("hey bakar mısın", "bilgisayar", None), ("hey yarın ne yapıyoruz", "jarvis", None), ("hey millet", "mehmet", None), ("hey size bir şey diyeceğim", "phase", None)]

# v1.8: work before the "kendini kapat" (1.7 closed at once and did none of it)
WORK_FIRST = [("Şimdi bunu aşağı al Sercan Kumral'ın videosunu aç en son Sercan Kumral'ın videosunu açıp f11 yap kendini kapat", "Şimdi bunu aşağı al Sercan Kumral'ın videosunu aç en son Sercan Kumral'ın videosunu açıp f11 yap"),
              ("Discord'u aç, sonra da kendini kapat.", "Discord'u aç"), ("YouTube'u kapat kendini de kapat", "YouTube'u kapat"), ("videoyu tam ekran yapıp kendini kapat", "videoyu tam ekran yapıp"),
              ("sesi yüzde 30 yap Spotify'da şarkıyı başlat ve ondan sonra kendini kapatabilirsin görüşürüz", "sesi yüzde 30 yap Spotify'da şarkıyı başlat"),
              ("tamam mı Kendini kapat kapat Defol git", ""), ("tamam kapat kendini kapat", ""), ("kapattı Kendini kapat demiştim sana ben", ""), ("hadi git kendini kapat", ""), ("kendini kapat", ""),
              ("kanka kendini kapatır mısın artık", ""), ("Discord'u aç", ""), ("mikrofonu kapat kendini kapat", ""), ("kendini kapatmadan önce Discord'u aç", "")]
# v1.9: talk in the room went to the agent; the agent was started on scraps
TALK = ["Ha Dün hiç uyumadım yemin ederim kanka dün hiç gözümü kırpmadım valla", "ama sonuçta yani uzak yani bence", "ben dün akşam çok yorgundum valla", "adam geldi bana baktı gitti ya"]
NOT_TALK = ["YouTube'da Serap Özkan'ı ara kanalına gir", "bana aşırı hızlı bir şekilde spotify'da lumi'nin en çok dinlenen şarkısını bulup aç", "ekranda ne yazıyor", "dün indirdiğim dosyayı açar mısın", "şu videonun altındaki yorumları görmek istiyorum",
            "Volkan'ın bana attığı son mesajı oku", "Instagram mesajlar", "Volkan bana ne yazmış", "dün gönderdiğim mesajı bul bana", "hava bugün nasıl olacak acaba"]
ASKS = ["Discord'u aç", "saat kaç", "aşağı", "bunu kapatır mısın", "şunu açsana", "cmd'yi açıp", "bir film izleyelim", "bu kadar mı"]
NOT_ASKS = ["tam", "öyle işte", "Tamam şimdi senden şunu bana 19", "Serap Özkan"]
LATER = ["işin bitince kendini kapat", "bunu bitirdikten sonra kendini kapat", "sonra kendini kapat"]
NOT_LATER = ["kendini kapat", "tamam kendini kapat", "sonra Discord'u aç"]


def main():
    class H(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *a):
            pass
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(H, directory=str(UI)))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    bad = []
    with sync_playwright() as p:
        page = p.chromium.launch().new_page()
        page.goto(f"http://127.0.0.1:{srv.server_address[1]}/index.html?test=1&stt=off")
        page.wait_for_function("() => window.__words")
        f = lambda fn, t: page.evaluate(f"t => {{ const w = window.__words; return w.{fn}(" + ("t" if fn == "soundsFinished" else "w.normSpeech(t)") + ") }", t)
        for fn, yes, no in [("wantsStop", STOP, NOT_STOP), ("isPush", PUSH, NOT_PUSH), ("soundsFinished", DONE, WAIT),
                            ("wantsDeaf", DEAF, NOT_DEAF), ("deafLater", LATER, NOT_LATER), ("isTalk", TALK, NOT_TALK), ("asksFor", ASKS, NOT_ASKS), ("hasParts", PARTS, NOT_PARTS), ("corrects", CORRECTS, NOT_CORRECTS)]:
            for t in yes:
                if not f(fn, t):
                    bad.append(f"{fn}({t!r}) should be true")
            for t in no:
                if f(fn, t):
                    bad.append(f"{fn}({t!r}) should be false")
        for text, want in WORK_FIRST:
            got = page.evaluate("t => window.__words.beforeDeaf(t)", text)
            if got != want:
                bad.append(f"beforeDeaf({text!r}) = {got!r}, want {want!r}")
        for text, name, want in CALLED:
            got = page.evaluate("([t, n]) => window.__words.called(t, n)", [text, name])
            if got != want:
                bad.append(f"called({text!r}, {name!r}) = {got!r}, want {want!r}")
        # a spelling learned in the settings
        if page.evaluate("() => window.__words.called('hey peynir gel', 'phase', ['peynir'])") != "gel":
            bad.append("a learned spelling is not recognised")
        if page.evaluate("() => window.__words.learned('Hey Feyz')") != "feyz":
            bad.append("learned() keeps the hey")
    for b in bad:
        print("  FAIL", b)
    print("words:", "OK" if not bad else f"{len(bad)} FAILED")
    sys.exit(1 if bad else 0)


main()
