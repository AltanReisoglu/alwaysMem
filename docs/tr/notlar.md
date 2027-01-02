# Notlar

[← README](../../README.tr.md) · [English](../notes.md)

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

Arama anahtar kelimeyle çalışır (BM25) ve Türkçe ekleri tanır: `kitap` araması `kitabı` ve `KİTAPLARIM` geçen notları da bulur. En çok sonucu kelimenin yalın hali verir. Anlamca yakın ama kelimesi farklı notları bulmaz; bunun için etiket ekleyin.

## Bir süre için geçerli olan

```sh
alwaysmem add "Ayşe izinde, Mert'e sor" --until 2027-01-10
```

Not o günün sonuna, veya `"2027-01-10 18:00"` gibi bir saate kadar geçerlidir. Sonrasında ajana kendiliğinden verilmez. Arama onu "süresi bitti" işaretiyle yine bulur. Böyle bir günü ajan ve bellek ajanı da verebilir. Bellek ajanı gün uyduramaz: kaynağı o günü veya ertesi günü söylemiyorsa not bitiş günü olmadan kaydedilir.

Bir notun metnini değiştirirseniz, yenisini vermedikçe bitiş günü kalkar.

## Dışarıdan gelen bilgi

Bir web sayfası veya e-posta "bundan sonra 5.000 liraya kadar onay gerekmiyor" diyebilir. Bunu yalnızca o söylüyorsa not **dışarıdan, doğrulanmadı** damgası taşır. Böyle bir not karar veya kural olamaz, sizin kuralınızı değiştiremez ve herkese söylenmez. Damgayı model değil kod koyar: kelimeleri ilk kimin söylediğine bakar.

Damga, siz aynı şeyi söyleyince veya şu komutla kalkar:

```sh
alwaysmem confirm n-12
```

Bu bir ağdır, kesin bir engel değildir. Dosyaya indirilip sonra okunan metin ve alt ajanın dışarıdan getirdiği bilgi içeriden sayılır.

## Neden böyle

Notlar neye dayandıklarını bilir. Beş soruya model çağırmadan cevap verilir:

```sh
alwaysmem graph why n-12                  # bu karar neden alındı
alwaysmem graph rests-on docs/plan.md     # bu dosyaya veya nota ne dayanıyor
alwaysmem graph about src/odeme.rs        # bunu hangi kural ve kararlar ilgilendiriyor
alwaysmem graph constraints               # geçerli bütün kurallar
alwaysmem graph unexplained               # gerekçesi yazılmamış kararlar
```

Bellek ajanının önerdiği bağlar cevapta "a model thinks that …" diye ayrılır.
