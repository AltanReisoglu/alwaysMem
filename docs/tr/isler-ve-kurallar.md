# İşler, sözler ve kurallar

[← README](../../README.tr.md) · [English](../jobs-and-rules.md)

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

## Vakti gelen işler

Ajan söz verdiğinde veya takvimli bir iş aldığında bunu `owe` aracıyla yazar. alwaysMem ajanı kendisi uyandırmaz, ama vakti gelen iş var mı diye model çalıştırmadan söyler. Bunu cron'a koyabilirsiniz:

```sh
alwaysmem due && ajanimi-baslat
```

Ajan birden çok kişiyle konuşuyorsa `alwaysmem due --json` her işin kime ait olduğunu `belongs_to` alanında söyler. Ajanı o `person` ile uyandırın, yoksa işin ne olduğunu göremez.

Sizin istediğiniz ile ajanın buna eklediği ayrı tutulur. Siz günlük rapor istediyseniz ve ajan "rakam Ayşe'den gelene kadar bekletirim" diye karar verdiyse, bu `added` alanına yazılır. Sonra sizin isteğiniz gibi değil, ajanın değişebilecek kendi planı olarak söylenir.

Ajan bir sözü yerine getirip kapatmayı unutabilir. Bu yüzden vakti gelmiş bir sözün kelimelerinin çoğu, o zamandan sonraki bir adımda geçiyorsa o adım da yanında söylenir: "Bu adımla yapılmış olabilir". Yalnızca kelimeler bir şey kanıtlamaz, kararı ajan verir. Asla iki kez olmaması gereken işe [anahtar](#bir-iş-iki-kez-yapılmasın) gerekir.

## Takılınca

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

## Kurallarınız

Bir işle birlikte verdiğiniz kural, o işten hemen önce kelimesi kelimesine söylenir:

```sh
alwaysmem add "Önce testleri çalıştır" --kind constraint --when "git push"
```

- Ajan `git push` diyince adım **bir kez durdurulur** ve kural söylenir. Yeniden denerse geçer. Bu bir yasak değildir. Durdurmanın nedeni, Claude Code'un o anda eklenen metni modele ancak komut çalıştıktan sonra göstermesidir.
- `preferences.md` içindeki bir satırın sonuna `[when: git push]` yazmak da aynı işi görür.
- `--when` bir komut, araç adı veya dosya yolu parçası olabilir, en az 5 karakterdir.
- `--until 2027-01-10`, "bu hafta yayına çıkma" gibi bir kuralın son günüdür. O gün bitince kural hiçbir işi durdurmaz ve üç gün boyunca ajana bittiği söylenir. Her [notta](notlar.md#bir-süre-için-geçerli-olan) çalışır.
- Kuralları ajan da kaydedebilir ve sözünüze sizin demediğiniz bir şey ekleyebilir. Bu yüzden uyanınca, ajanın yazdığı her kuralın altında sizin o mesajınız durur; yeter ki yer olsun ve o an dinleyen kişi bu mesajı duyabilsin.
- Kural, yeni bir uyanıştan veya 30 adımdan sonra yeniden söylenir. Uyanınca gelen metinde zaten varsa sonraki 10 adımda iş durdurulmaz.
- Durdurulan adımla aynı saniyede başlayan eşleri de durur, çünkü ajan nedenini henüz okumamıştır.

## Eskimiş olabilecek notlar

Bir not okunan bir dosyaya dayanıyorsa ve dosya sonradan değiştiyse, not "yeniden bak" işaretiyle gösterilir. Silinmez.

## Uyarılar yararlı mı

Uyarıların beşte biri rastgele gizlenir ve öyle kaydedilir. Kurallarınız hiç gizlenmez. `alwaysmem hints`, söylenen ve gizlenen uyarılardan sonra aynı hatanın sürüp sürmediğini yan yana gösterir. `alwaysmem replay <dosya>` ise kayıtlı bir koşuda nerede konuşacağını gösterir ve belleğe bir şey yazmaz.

| Değişken | Ne yapar |
|---|---|
| `ALWAYSMEM_SKIP_HINTS` | `all` veya kapatılacak kuralların virgüllü listesi. Kurallarınızın adı `constraint` |
| `ALWAYSMEM_HIDE_ONE_IN` | Kaç uyarıdan birinin gizleneceği. `0` hiçbirini gizlemez |
