<p align="center">
  <img src="docs/images/banner.png" width="100%" alt="Tek bir ipten örülmüş alwaysMem yazısı. İpten, üzerinde düğümler olan renkli ipler sarkıyor.">
</p>

<h1 align="center">alwaysMem</h1>

<p align="center">
  <b>Hiç kapanmayan yapay zekâ ajanları için kalıcı bellek.</b><br>
  Ajanınız çökse de nerede kaldığını, kime ne söz verdiğini ve hangi işi zaten yaptığını bilir.
</p>

<p align="center">
  <a href="https://rustup.rs"><img alt="Rust 1.89 veya üstü" src="docs/images/rust.svg"></a>
  <img alt="Linux'ta denendi" src="docs/images/platform.svg">
  <a href="LICENSE"><img alt="MIT lisansı" src="docs/images/lisans.svg"></a>
  <a href="#durum"><img alt="Geliştirme aşamasında" src="docs/images/durum.svg"></a>
</p>

<p align="center"><a href="README.md">English</a> · Türkçe</p>

<p align="center">
  <a href="#hızlı-başlangıç">Hızlı başlangıç</a> ·
  <a href="#neler-yapar">Neler yapar</a> ·
  <a href="#nasıl-çalışır">Nasıl çalışır</a> ·
  <a href="#ne-kadar-yarıyor">Ölçümler</a> ·
  <a href="#belgeler">Belgeler</a>
</p>

---

**Her ajana takılır:** Claude Code'a, Hermes'e, MCP bilen ajanlara ve kendi yazdığınız 50 satırlık ajana. Bir JSON girer, bir JSON çıkar.

Rust ile yazılmış tek bir programdır ve bilgisayarınızda çalışır. Hesap istemez. Siz [bellek ajanını](docs/tr/bellek-ajani.md) açmadıkça internete bağlanmaz ve model çağırmaz.

## Ajan işin ortasında çökerse

Ajan aylık raporu gönderirken öldü. Yeniden açıldığında eline geçen metin, kısaltılmış haliyle:

```text
## What you owe
- UNKNOWN: ./rapor-gonder.sh. It began and has no known result (2026-12-27 21:33,
  key `rapor/2026-12`). Find out whether it happened, and then finish the key as done
  or not_done. Don't just repeat it.
- y-1 promise: ödeme sayfası bitince Ayşe'ye haber ver (for Ayşe), due 2026-12-28T06:00:00Z

## Where the work stands
g-1 Goal: Ödeme sayfasını yenile
Next: iade testini düzelt
Tried and failed: testi 5432 portunda çalıştırmak, because o portta veritabanı yok
```

Raporu yine de körlemesine göndermeye kalkarsa durdurulur, gönderilmiş rapor da ikinci kez gitmez:

```console
$ alwaysmem once rapor/2026-12 -- ./rapor-gonder.sh
alwaysmem: "rapor/2026-12" began at 2026-12-27 21:33 and nobody knows what came of it. …

$ alwaysmem job rapor/2026-12 not-done      # baktık, gitmemiş
"rapor/2026-12" is not_done

$ alwaysmem once rapor/2026-12 -- ./rapor-gonder.sh
Rapor gönderildi

$ alwaysmem once rapor/2026-12 -- ./rapor-gonder.sh
alwaysmem: "rapor/2026-12" was done already, at 2026-12-27 21:33
```

## Neler yapar

**Ajan hep açık kalabilsin diye**
- [Aynı işi iki kez yaptırmaz](docs/tr/isler-ve-kurallar.md#bir-iş-iki-kez-yapılmasın): e-posta, ödeme veya PR gibi işler başlamadan önce diske yazılır.
- [Sözleri ve takvimli işleri tutar](docs/tr/isler-ve-kurallar.md#vakti-gelen-işler): vakti gelen bir şey var mı, model çalıştırmadan söyler.
- [Kişileri ayrı tutar](docs/tr/kisiler.md): bir kişinin söylediğini başkasına anlatmaz.

**Uzun işte yolunu kaybetmesin diye**
- **Görev durumu:** hedef, sıradaki adım ve işe yaramayan yollar, bağlam özetlense de kalır.
- [Takılınca uyarır](docs/tr/isler-ve-kurallar.md#takılınca): aynı hatada dönüp duran ajana bunu söyler.
- [Kurallarınızı tam zamanında hatırlatır](docs/tr/isler-ve-kurallar.md#kurallarınız): "önce testleri çalıştır" kuralını `git push` anında söyler.
- [Neden böyle yapıldığını bilir](docs/tr/notlar.md#neden-böyle): her karar gerekçesine ve kaynağına bağlıdır.

**İzini takip eden ikinci bir ajanla**
- [Bellek ajanı](docs/tr/bellek-ajani.md) asıl ajanın adımlarını okur, onun yazmayı unuttuğunu not eder ve unutmak üzere olduğunu hatırlatır. Kapalı gelir, günlük harcama sınırını siz koyarsınız.
- [Dışarıdan geleni işaretler](docs/tr/notlar.md#dışarıdan-gelen-bilgi): yalnızca bir web sayfasının veya e-postanın söylediği şey, kural yerine geçemez.

**Sırada: kendini geliştirme (RSI)**
- Ajan hatalarından ders çıkaracak, ama bir ders ancak işe yaradığı sınanınca kullanılacak. Tasarımı [mimaride](mimari.md#rsi-kendini-geliştirme), kodu henüz yok.

## Hızlı başlangıç

**1. Kurun.** [Rust](https://rustup.rs) 1.89 veya üstü ve bir C derleyicisi gerekir.

```sh
cargo install --locked --git https://github.com/AltanReisoglu/alwaysMem alwaysmem
```

**2. Deneyin.**

```console
$ alwaysmem add "Test veritabanı 5433 portunda"
saved as n-1

$ echo '{"text": "veritabanının portu neydi?"}' | alwaysmem agent message
{"allow":true,"context":"Notes from memory … [n-1] 2026-12-27 Test veritabanı 5433 portunda", …}
```

**3. Ajanınıza takın.**

| Ajanınız | Nasıl |
|---|---|
| Claude Code | `claude mcp add --scope user alwaysmem -- ~/.cargo/bin/alwaysmem serve` ve [hook'lar](docs/tr/baglama.md#claude-code) |
| Python ile yazdığınız | [alwaysmem.py](examples/python/alwaysmem.py) dosyasını yanına kopyalayın |
| Başka bir dilde veya kapsayıcıda | [HTTP](docs/tr/baglama.md#http) ya da `alwaysmem agent` |
| Hermes | [Hazır eklenti](docs/tr/baglama.md#hermes) |
| MCP bilen başka bir ajan | `alwaysmem serve` komutunu [stdio sunucusu](docs/tr/baglama.md#mcp-bilen-diğer-ajanlar) olarak ekleyin |

Python'da hepsi bu kadar:

```python
from alwaysmem import Memory

memory = Memory(project="my-bot")
context = memory.wake()                       # sistem istemine ekleyin
context = memory.message("Raporu gönder")     # kullanıcının mesajına ekleyin

step = memory.before("send_mail", {"to": "ali"}, key="rapor/2026-12")
if step.allow:                                # rapor daha önce gittiyse False
    send_mail("ali")                          # sizin aracınız
    memory.after("send_mail", {"to": "ali"}, output="sent", ok=True, key="rapor/2026-12")

memory.end("Gönderdim")
```

Terminal kullanan eksiksiz bir örnek: [agent.py](examples/python/agent.py).

## Nasıl çalışır

Her ajanın hayatında aynı beş an vardır: `wake`, `message`, `before`, `after` ve `end`. Ajan bu anları haber verir, alwaysMem de gerekiyorsa kısa bir metin döndürür.

```mermaid
flowchart LR
    ajan["Ajanınız"] -->|"beş an"| kayit[("Olay kaydı<br/>yalnızca eklenir")]
    kayit --> bellek["Notlar, görevler,<br/>sözler, bağlar"]
    kayit --> refleks["Uyarılar<br/>sayar, karşılaştırır"]
    kayit -.->|"siz açarsanız"| izleyen["Bellek ajanı<br/>izi bir modelle okur"]
    izleyen -.->|"not yazar"| bellek
    bellek --> secici["Şu an ne<br/>söylenmeli?"]
    refleks --> secici
    izleyen -.-> secici
    secici -->|"kısa bir metin"| ajan
```

- **Asıl olan kayıttır.** Arama ve bağlar ondan üretilir. Görünüm bozulur veya silinirse kayıttan yeniden kurulur.
- **Her notun kaynağı bellidir:** hangi adımdan çıktığı ve kimin yazdığı.
- **Silmek gerçekten siler.** `alwaysmem erase` bir metni kayıttan ve bütün kopyalarından yok eder.

Ayrıntısı ve kararların nedenleri [mimari.md](mimari.md) dosyasında.

## Ne kadar yarıyor

Claude Code'a (Haiku) iki oturuma yayılan 8 görev verdik. İlk oturumda söylenen veya öğrenilen bir şey ikincisinde gerekiyordu.

| | Çözülen | Adım | Para |
|---|---|---|---|
| Belleksiz | 2 / 8 | 23 | 0,013 $ |
| Belleksiz, kalınca iki kez daha deneyen | 3 / 8 | 65 | 0,033 $ |
| Ham kaydı kendisi arayan | 4 / 8 | 26 | 0,016 $ |
| **alwaysMem, modelsiz** | **6 / 8** | 21 | 0,014 $ |
| **alwaysMem, bellek ajanıyla** | **7 / 8** | 19 | 0,020 $ |

**Bu sayılar küçük.** Görevleri biz yazdık, bellek gerektirsin diye seçtik ve her birini bir kez çalıştırdık.

**Henüz geçemediğimiz bir rakip var:** iki ortaklı bir dükkânın yardımcısını canlandıran provalarda, kendi not dosyasını tutan ajan son provada 7 denetimin 7'sinden, alwaysMem'li ajan 4'ünden geçti. Kaybın çoğu kişileri ayrı tutmaktan geliyor. Bütün sonuçlar, kötüleri de içinde, [mimaride](mimari.md#2-aşamanın-ölçümleri).

## Durum

- **Hazır:** olay kaydı, görevler, sözler, çift iş koruması, uyarılar, bellek ajanı, graf soruları, kişiler, Claude Code, Hermes, MCP ve HTTP bağlantıları.
- **Sırada:** gerçek bir ajanla 7 günlük deneme, sonra [ders çıkarma ve kendini geliştirme](mimari.md#yapım-sırası).

Bilmeniz gereken sınırlar:

- Yalnızca Linux'ta denendi.
- Arama kelimeyle çalışır, anlamca yakın ama kelimesi farklı notu bulmaz.
- Dosyaları yalnızca sizin kullanıcınız okuyabilir, ama şifreli değildirler.
- Kişileri ayrı tutmak bir süzgeçtir, kilit değil: terminal kullanabilen bir ajan dosyaları okuyabilir.

## Belgeler

| Belge | İçinde ne var |
|---|---|
| [Ajanınıza takın](docs/tr/baglama.md) | Beş an, Python, HTTP, Claude Code, Hermes, MCP |
| [İşler, sözler ve kurallar](docs/tr/isler-ve-kurallar.md) | Çift iş koruması, takvim, uyarılar, kurallarınız, ayarlar |
| [Bellek ajanı](docs/tr/bellek-ajani.md) | Açmak, sınırlamak, neye baktığını görmek, ömür özeti |
| [Notlar](docs/tr/notlar.md) | Terminal komutları, arama, dışarıdan gelen bilgi, graf soruları |
| [Birden çok kişi](docs/tr/kisiler.md) | Kim neyi duyar, gruplar, herkese açık konular |
| [Dosyalar ve gizlilik](docs/tr/dosyalar.md) | Neyin nerede durduğu, yedek, gerçekten silmek |
| [Mimari](mimari.md) | Tasarım, kararlar, ölçümler, yapım sırası |
| [Kaynak listesi](memories.md) | Ajan belleği üzerine okuduklarımız |

## Geliştirme

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
cargo install --locked --path crates/cli    # kendi değişikliğinizi kurar
```

Testler diske çok yazar. Linux'ta `TMPDIR=/dev/shm` ile belirgin biçimde hızlanır.

- `crates/core` belleğin kendisi. `crates/cli` komutlar, MCP, HTTP ve Claude Code çeviricisi. `connectors/hermes` Hermes eklentisi.
- [thirty_days.rs](crates/cli/tests/thirty_days.rs), hızlı saatle 30 gün yaşayan ve rastgele öldürülen bir ajandır: hiçbir iş iki kez yapılmamalı, hiçbir söz düşmemelidir.
- [test_in_hermes.py](connectors/hermes/test_in_hermes.py) eklentiyi kurulu Hermes'in içinde, hesap kullanmadan dener.

## Lisans

[MIT](LICENSE). Kullanabilir, değiştirebilir ve dağıtabilirsiniz. Tek koşul, telif satırını ve lisans metnini korumak.

<p align="center"><sub>
Görseldeki <b>quipu</b>: İnkalar kayıtlarını düğümlü iplerde tutardı. Burada da ana ip hiç bitmeyen kayıttır, sarkan her ip bir oturum, her düğüm bir adımdır. Kaynağı <a href="docs/images/banner.html">banner.html</a>.
</sub></p>
