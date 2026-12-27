# Bellek ajanı

[← README](../../README.tr.md) · [English](../memory-agent.md)

[Uyarılar](isler-ve-kurallar.md#takılınca) sayar ve karşılaştırır, okuduğunu anlamaz. Bellek ajanı ise asıl ajanın izini bir modelle okur: yazılmayan kararı, kuralı ve görevin nerede kaldığını not eder, unutulmak üzere olan bir şeyi hatırlatır. Asıl ajan onu beklemez. **Kapalı gelir**, çünkü para harcar ve ajanınızın adımlarını bir modele gönderir:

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

## Kendi modelinizi deneyin

Kendi modelinizi denemek için `alwaysmem exam <klasör>`, kayıtlı koşulardan not yazdırır ve sorularla sınar. `alwaysmem replay <dosya> --watch` ise bellek ajanının kayıtlı bir koşuda ne diyeceğini gösterir. İkisi de para harcar, `--most` ile sınırlanır.

## Bugüne kadar ne oldu

Bellek ajanı açıkken her on adımdan bir satır kalır: kim ne istedi, ne yapıldı, nasıl bitti. Satırlar biriktikçe onu bire iner, böylece aylar süren bir ömür de bir sayfada kalır.

```sh
alwaysmem life         # en eskiden yeniye, geçmişe gittikçe kabalaşır
alwaysmem life k-105   # bu satırın arkasındaki satırlar veya adımlar
```

Silinen bir adımı anlatan satır da silinir ve kalan adımlardan yeniden yazılır.
