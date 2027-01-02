# Birden çok kişiyle konuşan ajan

[← README](../../README.tr.md) · [English](../people.md)

Her anla birlikte `person` gönderin: değişmeyen bir ad veya numara. Ajanın o kişiyle konuşurken öğrendikleri, aldığı görevler ve verdiği sözler başkasına söylenmez.

```sh
echo '{"person": "telegram:123", "text": "Parti cuma günü"}' | alwaysmem agent message
```

- Herkes için olan bir şey açıkça paylaşılır: araçlarda `"share": true`, terminalde `--share`. Paylaşılan metnin tamamını herkes görür.
- Ajan bir kişiyle konuşurken not yazıyorsa kimin bileceğini söylemek zorundadır. `"share": false` olan bir notu, örneğin "Ayşe başka bir iş arıyor" bilgisini, ajan başkasıyla konuşurken veya kendi başına çalışırken bilmez.
- **Grup:** `person` alanına grubun adını, mesajla birlikte `speaker` alanına yazan kişiyi verin. Grupta konuşulanı gruptakiler ajanla baş başayken de duyar. Birinin özelde söylediği gruba hiç gitmez.
- `person` göndermeyen ajan yalnızca herkese ait olanı duyar. Ayrıca kaç kişiye özel işin vaktinin geldiğini, ne olduğunu görmeden, öğrenir.
- Terminalde siz her şeyi görürsünüz. `--person` ile bir kişinin gördüğüne bakabilirsiniz. Okunur Markdown dosyalarına kişiye özel hiçbir şey yazılmaz.
- Anahtarlı işler herkes için ortaktır: birinin yaptırdığı iş, başkası isteyince de ikinci kez yapılmaz.
- [Bellek ajanının](bellek-ajani.md) bir kişiden öğrendikleri de o kişide kalır. İstediğiniz konuları önceden herkese açabilirsiniz, o zaman kişinin "bunu herkese söyle" dediği de açılır:

```sh
alwaysmem watch on --open "fiyatlar, çalışma saatleri" --open-from "telegram:123"
```

- `--open-from` kimin sözünün herkes için geçerli olduğunu söyler. Vermezseniz herkesinki geçerlidir, yani yabancı biri de fiyatı değiştirebilir.
- Uzun bir mesaja cümle cümle bakılır. Yalnızca bir kısmı açıksa başkaları o cümleyi kişinin kendi sözleriyle duyar, modelin ondan çıkardığı hiçbir şeyi duymaz. "Bunu kimseye söyleme" mesajın tamamını kapatır, parola da öyle.
- Biri "17:00 ile 18:00 arası bana yazma" derse ajan bu saatleri herkesle konuşurken bilir, nedenini bilmez. Bunun için de `--open` gerekir.
- Ajan biriyle konuşurken geçmiş araması, ne aranırsa aransın, başkalarıyla konuşulanların gösterilmediğini söyler. Böylece ajan kaynağını bulamadığı ortak bir nottan şüphe etmez, kimse de başkasının ne konuştuğunu öğrenemez.
- **Bu bir süzgeçtir, kilit değil.** Dosyaları okuyabilen, yani terminal kullanabilen bir ajan, isterse hepsini okuyabilir.
