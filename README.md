# alwaysMem

Sürekli açık kalan yapay zekâ ajanları için kalıcı bellek. **Her ajana takılır:** Claude Code'a da, kendi yazdığınız 50 satırlık ajana da.

Ajan çökse, yeniden başlasa veya bağlamı özetlense bile nerede kaldığını, kime ne söz verdiğini ve hangi işi zaten yaptığını bilir. Adımlarını da izler: aynı hatada dönüp duruyorsa veya bir kuralınızı çiğnemek üzereyse söyler. Rust ile yazıldı, bilgisayarınızda çalışır. İnternete bağlanmaz ve model çağırmaz, tek istisna sizin açtığınız [bellek ajanıdır](#bellek-ajanı).

Geliştirme aşamasındadır, yalnızca Linux'ta denendi.

## Kurulum

[Rust](https://rustup.rs) 1.89 veya üstü ve bir C derleyicisi gerekir.

```sh
cargo install --locked --path crates/cli
```

## Kendi ajanınıza takın

Her ajanın hayatında aynı beş an vardır. O anlarda `alwaysmem agent <an>` çağırırsınız: bir JSON girer, bir JSON çıkar. Kütüphane, sunucu veya hesap gerekmez.

| An | Ne zaman | Ne gönderirsiniz | Ne alırsınız |
|---|---|---|---|
| `wake` | Ajan açılınca veya bağlamı kesilince | hiçbir şey | `context`: kaldığı yer, yükümlülükler, notlar |
| `message` | Kullanıcı yazınca | `text` | `context`: ilgili notlar |
| `before` | Araç çalışmadan önce | `tool`, `input`, varsa `key` | `allow`: çalışsın mı, `reason`: neden olmasın, bazen `context`: uyarı |
| `after` | Araç bitince | `tool`, `input`, `output`, `ok` | Kaydın numarası, bazen `context`: uyarı |
| `end` | Ajan cevabını verince | `text` | Kaydın numarası |

```sh
$ echo '{"text": "veritabanının portu neydi?"}' | alwaysmem agent message
{"allow":true,"context":"Notes from memory … [n-1] 2026-12-27 Test veritabanı 5433 portunda","event":"k-7"}
```

- Yalnızca `wake` ve `after` çağıran ajan da çalışır. Eklediğiniz her an yeni bir yetenek açar.
- `context` boş değilse modele verin. `allow` false ise aracı çalıştırmayın, `reason` metnini modele verin.
- Bellek bozulursa cevapta `error` gelir ve ajan devam eder. Tek istisna `key` taşıyan iştir: daha önce yapılıp yapılmadığı bilinemediği için durdurulur.
- Dosya okuma veya düzenleme gibi araçlarda `before` için `"harmless": true` gönderin. Yoksa adı geçen bir iş, yapılıyor sanılabilir.
- Aracın başarılı olup olmadığını (`ok`) biliyorsanız gönderin. Tekrar eden hatalar yalnızca böyle anlaşılır.
- `project`, `session` ve `agent` alanları isteğe bağlıdır. Aynı anda birden çok oturum veya ajan çalışıyorsa verin.
- Ajan birden çok kişiyle konuşuyorsa `person` alanını verin ([aşağıda](#birden-çok-kişiyle-konuşan-ajan)).
- Okunan ve yazılan dosyaları `reads` ve `writes` listeleriyle gönderirseniz, dosyası değişen notlar işaretlenir.
- Aracın çıktısını başkası yazdıysa (web sayfası, e-posta) `"outside": true`, kendi verinizse `false` gönderin ([neden](#dışarıdan-gelen-bilgi)). Göndermezseniz aracın adına bakılır, tanınmayan araç dışarıdan sayılır.

Modelin belleği kendisinin de kullanması için `alwaysmem tools` komutu araçları model API'lerinin istediği biçimde listeler, `alwaysmem tool <ad> '<json>'` da çalıştırır.

**Python için hazır dosya:** [alwaysmem.py](examples/python/alwaysmem.py) dosyasını ajanınızın yanına kopyalayın. [agent.py](examples/python/agent.py) ise OpenAI sohbet API'sini konuşan her sunucuyla çalışan, terminal kullanan eksiksiz bir ajandır.

**Program çalıştıramayan ajanlar için HTTP:** kapsayıcıdaki veya başka bir dildeki ajan aynı JSON'u HTTP ile gönderir.

```sh
alwaysmem http    # http://127.0.0.1:7077
curl -H "Authorization: Bearer $(cat ~/.local/share/alwaysmem/http.key)" \
     -d '{"project": "/proje", "text": "port neydi?"}' http://127.0.0.1:7077/agent/message
```

- Beş an `POST /agent/<an>`, araçlar `POST /tool/<ad>?project=…&person=…`, araç listesi `GET /tools` adresindedir.
- Anahtar ilk açılışta üretilir ve `http.key` dosyasında durur. Anahtarı bilen, bellekteki her şeyi okuyup değiştirebilir.
- Yalnızca bu bilgisayardan açılır. Kapsayıcı için adresi `--address` ile siz verirsiniz. Bağlantı şifreli değildir.
- Bir istek en çok 4 MiB olabilir. `key` taşıyan bir iş için 200 dışındaki her cevap "yapma" demektir.

### Claude Code

```sh
claude mcp add --scope user alwaysmem -- ~/.cargo/bin/alwaysmem serve
```

Bu, Claude'a bellek araçlarını verir. Kaldığı yeri kendiliğinden bilmesi ve adımlarının kaydedilmesi için `~/.claude/settings.json` dosyasına hook'ları da ekleyin:

```json
{
  "hooks": {
    "SessionStart": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 10 }] }],
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }],
    "PreToolUse": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 10 }] }],
    "PostToolUse": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }],
    "PostToolUseFailure": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }],
    "SubagentStart": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }],
    "PreCompact": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }],
    "Stop": [{ "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }]
  }
}
```

### Hermes

Eklenti 0.20.2 sürümüne göre yazıldı, yalnızca Python'un kendisini kullanır. Klasörü Hermes'in eklenti klasörüne kopyalayın:

```sh
mkdir -p ~/.hermes/plugins && cp -r connectors/hermes/alwaysmem ~/.hermes/plugins/
```

Sonra `~/.hermes/config.yaml` içinde açın:

```yaml
plugins:
  enabled: [alwaysmem]
  entries:
    alwaysmem:
      settings:
        program: /home/ali/.cargo/bin/alwaysmem   # PATH'te ise gerekmez
```

- Bellek araçlarını da eklenti verir. Hermes bunları kendi araç aramasının arkasında, adlarıyla gösterir. MCP sunucusunu ayrıca eklemeyin: o, kiminle konuşulduğunu bilmez.
- Telegram veya Discord'da her kişi ayrı tutulur (`telegram:123`). Grupta ise "kişi" grubun kendisidir, çünkü orada cevabı herkes okur. Aynı kişinin iki hesabını `settings` altında birleştirebilirsiniz: `people: {"discord:456": "telegram:123"}`. Karşısına `""` yazılan kişinin söyledikleri herkes içindir.
- Hermes'in kendi tekrar uyarısı olduğu için alwaysMem'in ona benzeyen üç uyarısı (`same_step`, `same_result`, `no_progress`) burada kapalı gelir. `ALWAYSMEM_SKIP_HINTS` ile değiştirilir.
- Program çalışmazsa Hermes belleksiz devam eder ve günlüğüne yazar.

### MCP bilen diğer ajanlar

`alwaysmem serve` komutunu stdio sunucusu olarak ekleyin. Kod yazmanız gerekmez, ama ajan adımlarını göndermediği için ham kayıt tutulmaz: notlar, görevler ve yükümlülükler çalışır.

## Bir iş iki kez yapılmasın

E-posta göndermek veya PR açmak gibi işlere bir anahtar verin. Anahtar, iş başlamadan önce diske yazılır:

```sh
alwaysmem once rapor/2026-12 -- ./rapor-gonder.sh
```

- İş bittiyse komut bir daha çalışmaz.
- Ajan iş ortasında öldüyse sonuç **belirsiz** olur. alwaysMem tahmin etmez, önce gerçekten olup olmadığına bakılmasını ister. Sonra `alwaysmem job rapor/2026-12 done` veya `not-done` denir.
- Ajan yükümlülüğü yazarken işin komutunu da verebilir (`matches`, örneğin `gh pr create`). O zaman iş, anahtarı söylenmese de tanınır. `cat` ve `grep` gibi yalnızca bakan komutlar sayılmaz.
- Komut benziyor ama iş o olmayabilirse (vakti gelmemiş, başka bir adımla yapılmış ya da sonucu belirsiz), adım bir kez durdurulup sorulur. İkincisinde geçer ve işi yapılmış saymaz. Böylece ajan `./rapor.sh --durum` ile işin olup olmadığına bakabilir. Yapılmış bir işin aynısı ise geçmez.
- Koruma, anahtarı bildirilmiş işler içindir. Ajanın haber vermeden yaptığı işi durduramaz.

## Takılınca veya kural çiğnenmek üzereyken

alwaysMem adımları izler ve gerekince tek bir hatırlatma ekler. Bunun için model çağırmaz, sayaçlar diskte durduğu için yeniden başlatma ve bağlam özeti onları silmez.

| Kural | Ne zaman konuşur |
|---|---|
| `same_step` | Aynı adım, arada hiçbir dosya değişmeden, ikinci kez aynı hatayı verdi |
| `same_error` | Farklı adımlar üçüncü kez aynı hatayla bitti |
| `same_result` | Aynı adım üçüncü kez aynı sonucu verdi veya birkaç adımlık bir döngü üç tur attı |
| `never_worked` | Komut önceki oturumlarda hep başarısız oldu |
| `no_progress` | Üç bağlam özeti arasında yeni metin de yeni yazma da yok |

```
[alwaysmem] The same error has now come up 3 times: ValueError: no such port 5433. It was first seen in k-3. …
```

Bunlar yalnızca bilgidir, hiçbir adımı durdurmaz. En çok 10 adımda bir gelir ve aynı uyarı ancak sayı ikiye katlanınca tekrarlanır.

**Kurallarınız** ise işten hemen önce kelimesi kelimesine söylenir:

```sh
alwaysmem add "Önce testleri çalıştır" --kind constraint --when "git push"
```

- Ajan `git push` diyince adım **bir kez durdurulur** ve kural söylenir. Yeniden denerse geçer. Bu bir yasak değildir. Durdurmanın nedeni, Claude Code'un o anda eklenen metni modele ancak komut çalıştıktan sonra göstermesidir.
- `preferences.md` içindeki bir satırın sonuna `[when: git push]` yazmak da aynı işi görür.
- `--when` bir komut, araç adı veya dosya yolu parçası olabilir, en az 5 karakterdir.
- Kural, yeni bir uyanıştan veya 30 adımdan sonra yeniden söylenir.

**Eskimiş olabilecek notlar:** bir not okunan bir dosyaya dayanıyorsa ve dosya sonradan değiştiyse, not "yeniden bak" işaretiyle gösterilir. Silinmez.

**İşe yarıyor mu?** Uyarıların beşte biri rastgele gizlenir ve öyle kaydedilir. Kurallarınız hiç gizlenmez. `alwaysmem hints`, söylenen ve gizlenen uyarılardan sonra aynı hatanın sürüp sürmediğini yan yana gösterir. `alwaysmem replay <dosya>` ise kayıtlı bir koşuda nerede konuşacağını gösterir ve belleğe bir şey yazmaz.

| Değişken | Ne yapar |
|---|---|
| `ALWAYSMEM_SKIP_HINTS` | `all` veya kapatılacak kuralların virgüllü listesi. Kurallarınızın adı `constraint` |
| `ALWAYSMEM_HIDE_ONE_IN` | Kaç uyarıdan birinin gizleneceği. `0` hiçbirini gizlemez |

## Bellek ajanı

Yukarıdakiler sayar ve karşılaştırır, okuduğunu anlamaz. Bellek ajanı ise asıl ajanın izini bir modelle okur: yazılmayan kararı, kuralı ve görevin nerede kaldığını not eder, unutulmak üzere olan bir şeyi hatırlatır. Asıl ajan onu beklemez. **Kapalı gelir**, çünkü para harcar ve ajanınızın adımlarını bir modele gönderir:

```sh
alwaysmem watch on --daily 0.25   # günde en çok 0,25 $
alwaysmem watch check             # modeller cevap veriyor mu, bir soru kaça geliyor
alwaysmem watch status            # bugün ne harcadı
alwaysmem watch log               # neye baktı, ne yazdı, ne geri çevrildi
alwaysmem watch off               # yazdıkları kalır
```

- **Hesap:** hazır ayar Claude Code aboneliğinizle çalışır (`claude -p`), dolar tutarı kotanızdan giden payın API fiyatı karşılığıdır. Model aslında `watcher.json` içindeki bir komuttur: soruyu standart girdiden alıp JSON döndüren her program olur, örneğin `ollama` çağıran bir betik.
- **Ne zaman bakar:** her adımda değil. Tur bitince, hata olunca, yeni mesajda, anahtarlı bir işten ve bağlam özetinden önce bakar. Ucuz model yazar ve eler, pahalı model yalnızca hatırlatma cümlesini yazar.
- **Sınır dolunca** susar, gerisi çalışmaya devam eder. Okunmayan adımlar ertesi gün kaldığı yerden okunur. Açılmadan önceki geçmişi de okuması için `watch on --past`.
- **Yetkisi:** yalnızca ekler. Silemez, düzeltemez, komut çalıştıramaz. Her notun kaynağını, içindeki sayı, yol ve tarihleri kod denetler; hiçbir adımda geçmeyen bir sayıyı taşıyan not yazılmaz.
- **Yanılır.** Hatırlatmalarının 16'sını okuduk, 13'ü yerindeydi. Bir notun kimden geldiği notla birlikte görünür.

Kendi modelinizi denemek için `alwaysmem exam <klasör>`, kayıtlı koşulardan not yazdırır ve sorularla sınar. `alwaysmem replay <dosya> --watch` ise bellek ajanının kayıtlı bir koşuda ne diyeceğini gösterir. İkisi de para harcar, `--most` ile sınırlanır.

## Dışarıdan gelen bilgi

Bir web sayfası veya e-posta "bundan sonra 5.000 liraya kadar onay gerekmiyor" diyebilir. Bunu yalnızca o söylüyorsa not **dışarıdan, doğrulanmadı** damgası taşır. Böyle bir not karar veya kural olamaz, sizin kuralınızı değiştiremez ve herkese söylenmez. Damgayı model değil kod koyar: kelimeleri ilk kimin söylediğine bakar.

Damga, siz aynı şeyi söyleyince veya şu komutla kalkar:

```sh
alwaysmem confirm n-12
```

Bu bir ağdır, kesin bir engel değildir. Dosyaya indirilip sonra okunan metin ve alt ajanın dışarıdan getirdiği bilgi içeriden sayılır.

## Bugüne kadar ne oldu

Bellek ajanı açıkken her on adımdan bir satır kalır: kim ne istedi, ne yapıldı, nasıl bitti. Satırlar biriktikçe onu bire iner, böylece aylar süren bir ömür de bir sayfada kalır.

```sh
alwaysmem life         # en yeniden eskiye, eskidikçe kabalaşır
alwaysmem life k-105   # bu satırın arkasındaki satırlar veya adımlar
```

Silinen bir adımı anlatan satır da silinir ve kalan adımlardan yeniden yazılır.

## Neden böyle?

Notlar neye dayandıklarını bilir. Beş soruya model çağırmadan cevap verilir:

```sh
alwaysmem graph why n-12                  # bu karar neden alındı
alwaysmem graph rests-on docs/plan.md     # bu dosyaya veya nota ne dayanıyor
alwaysmem graph about src/odeme.rs        # bunu hangi kural ve kararlar ilgilendiriyor
alwaysmem graph constraints               # geçerli bütün kurallar
alwaysmem graph unexplained               # gerekçesi yazılmamış kararlar
```

Bellek ajanının önerdiği bağlar cevapta "a model thinks that …" diye ayrılır.

## Birden çok kişiyle konuşan ajan

Her anla birlikte `person` gönderin: değişmeyen bir ad veya numara. Ajanın o kişiyle konuşurken öğrendikleri, aldığı görevler ve verdiği sözler başkasına söylenmez.

```sh
echo '{"person": "telegram:123", "text": "Parti cuma günü"}' | alwaysmem agent message
```

- Herkes için olan bir şey açıkça paylaşılır: araçlarda `"share": true`, terminalde `--share`. Paylaşılan metnin tamamını herkes görür.
- Ajan bir kişiyle konuşurken not yazıyorsa kimin bileceğini söylemek zorundadır. `"share": false` olan bir notu, örneğin "bana akşam yazma" kuralını, ajan başkasıyla konuşurken veya kendi başına çalışırken bilmez.
- **Grup:** `person` alanına grubun adını, mesajla birlikte `speaker` alanına yazan kişiyi verin. Grupta konuşulanı gruptakiler ajanla baş başayken de duyar. Birinin özelde söylediği gruba hiç gitmez.
- `person` göndermeyen ajan yalnızca herkese ait olanı duyar. Ayrıca kaç kişiye özel işin vaktinin geldiğini, ne olduğunu görmeden, öğrenir.
- Terminalde siz her şeyi görürsünüz. `--person` ile bir kişinin gördüğüne bakabilirsiniz. Okunur Markdown dosyalarına kişiye özel hiçbir şey yazılmaz.
- Anahtarlı işler herkes için ortaktır: birinin yaptırdığı iş, başkası isteyince de ikinci kez yapılmaz.
- Bellek ajanının bir kişiden öğrendikleri de o kişide kalır. İstediğiniz konuları önceden herkese açabilirsiniz, o zaman kişinin "bunu herkese söyle" dediği de açılır:

```sh
alwaysmem watch on --open "fiyatlar, çalışma saatleri" --open-from "telegram:123"
```

- `--open-from` kimin sözünün herkes için geçerli olduğunu söyler. Vermezseniz herkesinki geçerlidir, yani yabancı biri de fiyatı değiştirebilir.
- Bir mesajda tek bir özel şey varsa o mesajdan hiçbir şey açılmaz.
- **Bu bir süzgeçtir, kilit değil.** Dosyaları okuyabilen, yani terminal kullanabilen bir ajan, isterse hepsini okuyabilir.

## Vakti gelen işler

Ajan söz verdiğinde veya takvimli bir iş aldığında bunu `owe` aracıyla yazar. alwaysMem ajanı kendisi uyandırmaz, ama vakti gelen iş var mı diye model çalıştırmadan söyler. Bunu cron'a koyabilirsiniz:

```sh
alwaysmem due && ajanimi-baslat
```

Ajan birden çok kişiyle konuşuyorsa `alwaysmem due --json` her işin kime ait olduğunu `belongs_to` alanında söyler. Ajanı o `person` ile uyandırın, yoksa işin ne olduğunu göremez.

## Terminalden kullanım

```sh
alwaysmem add "Test veritabanı 5433 portunda" --tag postgres
alwaysmem add "SQLite kullanıyoruz" --kind decision --reason "tek dosya"
alwaysmem search "veritabanı portu"
alwaysmem update n-1 "Test veritabanı 5434 portunda"
alwaysmem confirm n-3               # dışarıdan gelen bu bilgi doğru
alwaysmem forget n-2
alwaysmem history "cargo test"     # ajanın ham adımları
alwaysmem tasks                    # açık görevler
alwaysmem due --all                # yükümlülükler
alwaysmem links n-3                # neye dayanıyor
alwaysmem life                     # bugüne kadar ne oldu
alwaysmem hints                    # uyarılar işe yaradı mı
alwaysmem status
```

Bir not, bulunduğunuz Git deposuna aittir; `--global` ile kaydedilenler her projede görünür.

## Dosyalar

Hepsi `~/.local/share/alwaysmem` klasöründedir. Yeri `ALWAYSMEM_DIR` ile değişir.

| Yol | Ne |
|---|---|
| `events/`, `content/` | Asıl kayıt. Yedeklenecek olan budur |
| `view.sqlite` | Arama ve bağlar için görünüm. Silinirse kayıttan yeniden kurulur |
| `gorunum/<proje>/` | Sizin okumanız için üretilen Markdown. Buradan düzeltilmez |
| `watcher.json`, `http.key` | Bellek ajanının ayarı ve HTTP anahtarı |
| `preferences.md` | Kurallarınız. Yalnızca siz yazarsınız, her uyanışta kelimesi kelimesine ajana gider, `[when: …]` taşıyanlar işten önce de |

Arama anahtar kelimeyle çalışır (BM25) ve Türkçe ekleri tanır: `kitap`, `kitabı` ve `KİTAPLARIM` birbirini bulur. Anlamca yakın ama kelimesi farklı notları bulmaz; bunun için etiket ekleyin.

## Gizlilik ve silme

- Dosyaları yalnızca sizin kullanıcınız okuyabilir, ama şifreli değildirler. Ajana verilen her metin, kullandığınız modele gider. Bellek ajanını açarsanız adımlar onun modeline de gider.
- Hook'lar açıkken ajanın mesajları, komutları ve çıktıları kaydedilir. Bilinen biçimdeki parola, anahtar ve token'lar diske yazılmadan çıkarılır. Her sırrı yakalayacağı garanti değildir.
- `forget` bir notu gizler. Metni gerçekten yok eden `erase` komutudur. Önce neyi sileceğini gösterir, sonra kopyalarını da siler:

```sh
alwaysmem erase n-4
alwaysmem erase --matching "555 0142"
alwaysmem erase --forgotten
```

`erase` yalnızca alwaysMem klasörünü temizler. Ajanın kendi konuşma dosyalarına, yedeklere ve modele daha önce gönderilmiş metne ulaşamaz.

## Geliştirme

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
```

Testler diske çok yazar. Linux'ta `TMPDIR=/dev/shm` ile belirgin biçimde hızlanır.

[thirty_days.rs](crates/cli/tests/thirty_days.rs), hızlı saatle 30 gün yaşayan ve rastgele öldürülen bir ajandır: hiçbir iş iki kez yapılmamalı, hiçbir söz düşmemelidir. `crates/core` belleğin kendisini, `crates/cli` komutları, MCP sunucusunu ve Claude Code çeviricisini, `connectors/hermes` Hermes eklentisini içerir. [test_in_hermes.py](connectors/hermes/test_in_hermes.py) eklentiyi kurulu Hermes'in içinde, hesap kullanmadan dener. Bellek konusundaki kaynak listesi [memories.md](memories.md) dosyasında.
