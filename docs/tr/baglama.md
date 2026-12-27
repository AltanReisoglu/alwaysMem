# Ajanınıza takın

[← README](../../README.tr.md) · [English](../connecting.md)

| Ajanınız | Nereye bakmalı |
|---|---|
| Kendi yazdığınız | [Beş an](#beş-an), [Python](#python), [HTTP](#http) |
| Claude Code | [Claude Code](#claude-code) |
| Hermes | [Hermes](#hermes) |
| MCP bilen başka bir ajan | [MCP](#mcp-bilen-diğer-ajanlar) |

## Beş an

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
- Ajan birden çok kişiyle konuşuyorsa `person` alanını verin ([Birden çok kişi](kisiler.md)).
- Okunan ve yazılan dosyaları `reads` ve `writes` listeleriyle gönderirseniz, dosyası değişen notlar işaretlenir.
- Aracın çıktısını başkası yazdıysa (web sayfası, e-posta) `"outside": true`, kendi verinizse `false` gönderin ([neden](notlar.md#dışarıdan-gelen-bilgi)). Göndermezseniz aracın adına bakılır, tanınmayan araç dışarıdan sayılır.

Modelin belleği kendisinin de kullanması için `alwaysmem tools` komutu araçları model API'lerinin istediği biçimde listeler, `alwaysmem tool <ad> '<json>'` da çalıştırır.

## Python

[alwaysmem.py](../../examples/python/alwaysmem.py) dosyasını ajanınızın yanına kopyalayın, Python'dan başka bir şey istemez. [agent.py](../../examples/python/agent.py) ise OpenAI sohbet API'sini konuşan her sunucuyla çalışan, terminal kullanan eksiksiz bir ajandır.

## HTTP

Program çalıştıramayan ajanlar içindir: kapsayıcıdaki veya başka bir dildeki ajan aynı JSON'u HTTP ile gönderir.

```sh
alwaysmem http    # http://127.0.0.1:7077
curl -H "Authorization: Bearer $(cat ~/.local/share/alwaysmem/http.key)" \
     -d '{"project": "/proje", "text": "port neydi?"}' http://127.0.0.1:7077/agent/message
```

- Beş an `POST /agent/<an>`, araçlar `POST /tool/<ad>?project=…&person=…`, araç listesi `GET /tools` adresindedir.
- Anahtar ilk açılışta üretilir ve `http.key` dosyasında durur. Anahtarı bilen, bellekteki her şeyi okuyup değiştirebilir.
- Yalnızca bu bilgisayardan açılır. Kapsayıcı için adresi `--address` ile siz verirsiniz. Bağlantı şifreli değildir.
- Bir istek en çok 4 MiB olabilir. `key` taşıyan bir iş için 200 dışındaki her cevap "yapma" demektir.

## Claude Code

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

## Hermes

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
- Hermes'in kendi tekrar uyarısı olduğu için alwaysMem'in ona benzeyen üç uyarısı (`same_step`, `same_result`, `no_progress`) burada kapalı gelir. [`ALWAYSMEM_SKIP_HINTS`](isler-ve-kurallar.md#takılınca) ile değiştirilir.
- Program çalışmazsa Hermes belleksiz devam eder ve günlüğüne yazar.

## MCP bilen diğer ajanlar

`alwaysmem serve` komutunu stdio sunucusu olarak ekleyin. Kod yazmanız gerekmez, ama ajan adımlarını göndermediği için ham kayıt tutulmaz: notlar, görevler ve yükümlülükler çalışır.
