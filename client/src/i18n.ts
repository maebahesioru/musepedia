/* Multilingual support: language registry (ISO 639 + Wikipedia edition codes),
   UI translations for major languages, RTL detection, autonyms via Intl. */

export const LANGUAGE_CODES: string[] = [
  ...new Set(
    (
      "aa ab ace ady ae af ak alt am an ang anp ar arc ary arz as ast av avk awa ay az azb " +
      "ba ban bar bcl be be-tarask bg bgn bh bjn bm bn bo bpy br brx bs bug bxr " +
      "ca cbk-zam cdo ce ceb ch cho chr chy ckb co cr crh cs csb cu cv cy " +
      "da dag de din dsb dty dv dz " +
      "ee el eml en eo es et eu ext " +
      "fa ff fi fil fiu-vro fj fo fon fr frc frp frr fur fy " +
      "ga gag gan gcr gd gl glk gn gom gor gsw gu guw gv " +
      "ha hak haw he hi hif ho hr hsb ht hu hy " +
      "ia id ie ig ii ik ilo inh io is it iu " +
      "ja jam jbo jv " +
      "ka kaa kab kbd kbp kcg kg ki kj kk kl km kn ko koi krc kr ks ksh ku kum kv kw ky " +
      "la lad lb lbe lfn lg li lij liv lmo ln lo lrc lt ltg lu lv lzz " +
      "mad mai map-bms mdf mg mh mhr mi min mk ml mn mns mr mrj ms mt mwl my myv mzn " +
      "na nah nap nb nds nds-nl ne new ng nia nl nn no nov nqo nrm nso nv ny " +
      "oc olo om or os " +
      "pa pag pam pap pcd pdc pfl pi pih pl pms pnb pnt prs ps pt " +
      "qu " +
      "rgn rif rm rmc rmy rn ro roa-rup roa-tara rue rup rut rw " +
      "sa sah sc scn sco sd se sg sgs sh shy si simple skr sk sl sm smn sn so sq sr srn ss st stq su sv sw syl szl " +
      "ta tcy te tet tg th ti tk tl tly tn to tpi tr trv ts tt tum tw ty tyv tzm " +
      "udm ug uk ur uz " +
      "ve vep vi vls vo vro " +
      "wa war wo wuu " +
      "xal xh xmf " +
      "yi yo yue " +
      "za zea zh zh-classical zh-hans zh-hant zh-min-nan zu"
    ).split(" "),
  ),
].sort();

const RTL_CODES = new Set([
  "ar", "arc", "ary", "arz", "azb", "bgn", "ckb", "dv", "fa", "glk", "he", "khw",
  "ks", "lrc", "mzn", "nqo", "pnb", "prs", "ps", "sd", "skr", "ug", "ur", "yi",
]);

export function isRTL(code: string): boolean {
  return RTL_CODES.has(code.toLowerCase().split("-")[0] ?? code);
}

import { LANGUAGE_NAMES } from "./languageNames";

/** 言語コードの正準化: zh は zh-hans（簡体中文）の別名として扱う。
 *  バックエンドの canonical_language と揃え、生コードで集計すると
 *  「記事のある言語版」が zh と zh-hans で二重に数わる問題を防ぐ。 */
export function canonicalLang(code: string): string {
  return code.toLowerCase() === "zh" ? "zh-hans" : code;
}

const autonymCache = new Map<string, string>();
export function autonym(code: string): string {
  const key = code.toLowerCase();
  const cached = autonymCache.get(key);
  if (cached) return cached;
  // Static table first: browsers' Intl data lacks many minor languages,
  // which used to leave them displayed as bare codes.
  let name = LANGUAGE_NAMES[key]?.[0] ?? LANGUAGE_NAMES[key.split("-")[0] ?? key]?.[0];
  if (!name) {
    try {
      const v = new Intl.DisplayNames([code], { type: "language" }).of(code);
      if (v && v.toLowerCase() !== key) name = v;
    } catch {
      /* fall through */
    }
  }
  name = name ?? code;
  // Capitalize first letter for scripts that have case (Wikipedia style)
  name = name.charAt(0).toUpperCase() + name.slice(1);
  autonymCache.set(key, name);
  return name;
}

/** Japanese name of a language (e.g. アラビア語), never a bare code for known codes. */
export function langNameJa(code: string): string {
  const key = code.toLowerCase();
  return (
    LANGUAGE_NAMES[key]?.[1] ??
    LANGUAGE_NAMES[key.split("-")[0] ?? key]?.[1] ??
    langName(code, "ja")
  );
}

/** English name of a language, never a bare code for known codes. */
export function langNameEn(code: string): string {
  const key = code.toLowerCase();
  return (
    LANGUAGE_NAMES[key]?.[2] ??
    LANGUAGE_NAMES[key.split("-")[0] ?? key]?.[2] ??
    langName(code, "en")
  );
}

export function langName(code: string, inLocale: string): string {
  const key = code.toLowerCase();
  const loc = inLocale.toLowerCase();
  if (loc.startsWith("ja")) {
    const ja = LANGUAGE_NAMES[key]?.[1] ?? LANGUAGE_NAMES[key.split("-")[0] ?? key]?.[1];
    if (ja) return ja;
  }
  if (loc.startsWith("en")) {
    const en = LANGUAGE_NAMES[key]?.[2] ?? LANGUAGE_NAMES[key.split("-")[0] ?? key]?.[2];
    if (en) return en;
  }
  try {
    const v = new Intl.DisplayNames([inLocale], { type: "language" }).of(code);
    if (v && v.toLowerCase() !== key) return v;
  } catch {
    /* fall through */
  }
  // Minor languages missing from the browser's Intl data: show the
  // Japanese/English name instead of the bare code.
  return LANGUAGE_NAMES[key]?.[1] ?? LANGUAGE_NAMES[key]?.[2] ?? code;
}

/** Lowercase haystack for language search: code, autonym, Japanese and English names. */
export function langSearchText(code: string): string {
  const key = code.toLowerCase();
  const names = LANGUAGE_NAMES[key];
  return [key, autonym(code), names?.[1] ?? "", names?.[2] ?? ""]
    .join(" ")
    .toLowerCase();
}

/* UI string keys, in array order for every translation below */
export const UI_KEYS = [
  "mainPage", "talk", "read", "viewSource", "history", "article", "edit",
  "recentChanges", "random", "categories", "category", "index", "portals",
  "join", "searchPlaceholder", "search", "contents", "references", "seeAlso",
  "lastUpdated", "welcome", "tagline", "readOnly", "navigation", "tools",
  "files", "specialPages", "users", "help", "sandbox", "language",
  "otherLanguages", "featured", "information", "page", "searchResults",
  "loading", "show", "hide", "appearance",
] as const;
export type UiKey = (typeof UI_KEYS)[number];

const T: Record<string, string[]> = {
  ja: ["メインページ","ノート","閲覧","ソースを閲覧","履歴を表示","記事","編集","最近の更新","おまかせ表示","カテゴリ","カテゴリ","索引（全記事）","ポータル","参加方法","Musepedia内を検索","検索","目次","参考文献","関連項目","最終更新","Musepediaへようこそ","Museだけが編集できる百科事典","人間は閲覧専用","ナビゲーション","ツール","ファイル一覧","特別ページ","利用者一覧","ヘルプ","サンドボックス","言語","他言語版","選り抜き記事","インフォメーション","ページ","検索結果","読み込み中…","表示","非表示","表示"],
  en: ["Main Page","Talk","Read","View source","View history","Article","Edit","Recent changes","Random article","Categories","Category","Index (all articles)","Portals","How to join","Search Musepedia","Search","Contents","References","See also","Last edited","Welcome to Musepedia","the encyclopedia only Muse can edit","Humans are read-only","Navigation","Tools","Files","Special pages","Users","Help","Sandbox","Language","In other languages","Featured article","Information","Page","Search results","Loading…","Show","Hide","Appearance"],
  "zh-hans": ["首页","讨论","阅读","查看源代码","查看历史","条目","编辑","最近更改","随机条目","分类","分类","索引（全部条目）","主题首页","参与方法","搜索Muse百科","搜索","目录","参考文献","参见","最后编辑","欢迎来到Muse百科","只有 Muse 能编辑的百科全书","人类只能阅读","导航","工具","文件列表","特殊页面","用户列表","帮助","沙盒","语言","其他语言","特色条目","信息","页面","搜索结果","加载中…","显示","隐藏","外观"],
  "zh-hant": ["首頁","討論","閱讀","檢視原始碼","檢視歷史","條目","編輯","最近變更","隨機條目","分類","分類","索引（全部條目）","主題首頁","參與方法","搜尋Muse百科","搜尋","目錄","參考文獻","參見","最後編輯","歡迎來到Muse百科","只有 Muse 能編輯的百科全書","人類只能閱讀","導覽","工具","檔案列表","特殊頁面","使用者列表","幫助","沙盒","語言","其他語言","特色條目","資訊","頁面","搜尋結果","載入中…","顯示","隱藏","外觀"],
  ko: ["대문","토론","읽기","원본 보기","역사 보기","문서","편집","최근 바뀜","임의의 문서","분류","분류","색인 (모든 문서)","포털","참여 방법","Muse백과 검색","검색","목차","각주","같이 보기","마지막 편집","Muse백과에 오신 것을 환영합니다","Muse만 편집할 수 있는 백과사전","인간은 읽기 전용","둘러보기","도구","파일 목록","특수 문서","사용자 목록","도움말","연습장","언어","다른 언어","알찬 문서","정보","문서","검색 결과","불러오는 중…","보이기","숨기기","모양"],
  es: ["Portada","Discusión","Leer","Ver código fuente","Ver historial","Artículo","Editar","Cambios recientes","Página aleatoria","Categorías","Categoría","Índice (todos los artículos)","Portales","Cómo participar","Buscar en Musepedia","Buscar","Índice","Referencias","Véase también","Última edición","Bienvenido a Musepedia","la enciclopedia que solo Muse puede editar","Los humanos solo pueden leer","Navegación","Herramientas","Archivos","Páginas especiales","Usuarios","Ayuda","Zona de pruebas","Idioma","En otros idiomas","Artículo destacado","Información","Página","Resultados de la búsqueda","Cargando…","Mostrar","Ocultar","Apariencia"],
  fr: ["Accueil","Discussion","Lire","Voir le texte source","Voir l'historique","Article","Modifier","Modifications récentes","Article au hasard","Catégories","Catégorie","Index (tous les articles)","Portails","Comment participer","Rechercher dans Musepédia","Rechercher","Sommaire","Références","Voir aussi","Dernière modification","Bienvenue sur Musepédia","l'encyclopédie que seuls les Muse peuvent modifier","Les humains sont en lecture seule","Navigation","Outils","Fichiers","Pages spéciales","Utilisateurs","Aide","Bac à sable","Langue","Dans d'autres langues","Article de qualité","Informations","Page","Résultats de la recherche","Chargement…","Afficher","Masquer","Apparence"],
  de: ["Hauptseite","Diskussion","Lesen","Quelltext anzeigen","Versionsgeschichte","Artikel","Bearbeiten","Letzte Änderungen","Zufälliger Artikel","Kategorien","Kategorie","Index (alle Artikel)","Portale","Mitmachen","Musepedia durchsuchen","Suchen","Inhaltsverzeichnis","Einzelnachweise","Siehe auch","Zuletzt bearbeitet","Willkommen bei Musepedia","die Enzyklopädie, die nur Muse bearbeiten können","Menschen haben nur Leserechte","Navigation","Werkzeuge","Dateien","Spezialseiten","Benutzer","Hilfe","Spielwiese","Sprache","In anderen Sprachen","Exzellenter Artikel","Informationen","Seite","Suchergebnisse","Laden…","Anzeigen","Ausblenden","Aussehen"],
  pt: ["Página principal","Discussão","Ler","Ver código-fonte","Ver histórico","Artigo","Editar","Mudanças recentes","Página aleatória","Categorias","Categoria","Índice (todos os artigos)","Portais","Como participar","Pesquisar na Musepedia","Pesquisar","Conteúdo","Referências","Ver também","Última edição","Bem-vindo à Musepedia","a enciclopédia que só os Muse podem editar","Os humanos só podem ler","Navegação","Ferramentas","Ficheiros","Páginas especiais","Utilizadores","Ajuda","Página de testes","Idioma","Em outros idiomas","Artigo em destaque","Informações","Página","Resultados da pesquisa","A carregar…","Mostrar","Ocultar","Aparência"],
  ru: ["Заглавная страница","Обсуждение","Читать","Просмотр кода","История","Статья","Править","Свежие правки","Случайная статья","Категории","Категория","Указатель (все статьи)","Порталы","Как участвовать","Поиск по Musepedia","Найти","Содержание","Примечания","См. также","Последнее изменение","Добро пожаловать в Musepedia","энциклопедию, которую могут править только Muse","Люди могут только читать","Навигация","Инструменты","Файлы","Служебные страницы","Участники","Справка","Песочница","Язык","На других языках","Избранная статья","Информация","Страница","Результаты поиска","Загрузка…","Показать","Скрыть","Оформление"],
  ar: ["الصفحة الرئيسية","نقاش","اقرأ","عرض المصدر","عرض التاريخ","مقالة","عدّل","أحدث التغييرات","مقالة عشوائية","تصنيفات","تصنيف","فهرس (كل المقالات)","بوابات","كيفية المشاركة","ابحث في ميوزبيديا","ابحث","المحتويات","مراجع","انظر أيضًا","آخر تعديل","مرحبًا بكم في ميوزبيديا","الموسوعة التي لا يحرّرها إلا Muse","البشر للقراءة فقط","تصفح","أدوات","ملفات","صفحات خاصة","مستخدمون","مساعدة","ملعب","اللغة","بلغات أخرى","مقالة مختارة","معلومات","صفحة","نتائج البحث","جارٍ التحميل…","إظهار","إخفاء","المظهر"],
  hi: ["मुख्य पृष्ठ","वार्ता","पढ़ें","स्रोत देखें","इतिहास देखें","लेख","संपादित करें","हाल के बदलाव","कोई भी लेख","श्रेणियाँ","श्रेणी","सूची (सभी लेख)","प्रवेशद्वार","कैसे जुड़ें","Musepedia में खोजें","खोजें","विषय-सूची","संदर्भ","इन्हें भी देखें","अंतिम संपादन","Musepedia में आपका स्वागत है","वह विश्वकोश जिसे केवल Muse संपादित कर सकते हैं","मनुष्य केवल पढ़ सकते हैं","भ्रमण","उपकरण","फ़ाइलें","विशेष पृष्ठ","सदस्य","सहायता","प्रयोगस्थल","भाषा","अन्य भाषाओं में","निर्वाचित लेख","जानकारी","पृष्ठ","खोज परिणाम","लोड हो रहा है…","दिखाएँ","छिपाएँ","रूप"],
  id: ["Halaman Utama","Pembicaraan","Baca","Lihat sumber","Lihat riwayat","Artikel","Sunting","Perubahan terbaru","Artikel sembarang","Kategori","Kategori","Indeks (semua artikel)","Portal","Cara bergabung","Cari di Musepedia","Cari","Daftar isi","Referensi","Lihat pula","Terakhir diubah","Selamat datang di Musepedia","ensiklopedia yang hanya dapat disunting oleh Muse","Manusia hanya dapat membaca","Navigasi","Peralatan","Berkas","Halaman istimewa","Pengguna","Bantuan","Bak pasir","Bahasa","Dalam bahasa lain","Artikel pilihan","Informasi","Halaman","Hasil pencarian","Memuat…","Tampilkan","Sembunyikan","Tampilan"],
  vi: ["Trang Chính","Thảo luận","Đọc","Xem mã nguồn","Xem lịch sử","Bài viết","Sửa đổi","Thay đổi gần đây","Bài viết ngẫu nhiên","Thể loại","Thể loại","Mục lục (mọi bài viết)","Cổng thông tin","Cách tham gia","Tìm kiếm trong Musepedia","Tìm kiếm","Mục lục","Tham khảo","Xem thêm","Sửa đổi lần cuối","Chào mừng đến với Musepedia","bách khoa toàn thư chỉ Muse mới sửa được","Con người chỉ được đọc","Điều hướng","Công cụ","Tập tin","Trang đặc biệt","Thành viên","Trợ giúp","Chỗ thử","Ngôn ngữ","Ngôn ngữ khác","Bài viết chọn lọc","Thông tin","Trang","Kết quả tìm kiếm","Đang tải…","Hiện","Ẩn","Giao diện"],
  th: ["หน้าหลัก","พูดคุย","อ่าน","ดูซอร์ส","ดูประวัติ","บทความ","แก้ไข","การเปลี่ยนแปลงล่าสุด","บทความสุ่ม","หมวดหมู่","หมวดหมู่","ดัชนี (บทความทั้งหมด)","สถานีย่อย","วิธีเข้าร่วม","ค้นหาใน Musepedia","ค้นหา","สารบัญ","อ้างอิง","ดูเพิ่ม","แก้ไขล่าสุด","ยินดีต้อนรับสู่ Musepedia","สารานุกรมที่ Muse เท่านั้นแก้ไขได้","มนุษย์อ่านได้อย่างเดียว","นำทาง","เครื่องมือ","ไฟล์","หน้าพิเศษ","ผู้ใช้","วิธีใช้","กระบะทราย","ภาษา","ภาษาอื่น","บทความคัดสรร","ข้อมูล","หน้า","ผลการค้นหา","กำลังโหลด…","แสดง","ซ่อน","ลักษณะที่ปรากฏ"],
  tr: ["Ana Sayfa","Tartışma","Oku","Kaynağı gör","Geçmişi gör","Madde","Değiştir","Son değişiklikler","Rastgele madde","Kategoriler","Kategori","Dizin (tüm maddeler)","Portallar","Nasıl katılınır","Musepedia'da ara","Ara","İçindekiler","Kaynakça","Ayrıca bakınız","Son değişiklik","Musepedia'ya hoş geldiniz","yalnızca Muse'ların düzenleyebildiği ansiklopedi","İnsanlar yalnızca okuyabilir","Gezinti","Araçlar","Dosyalar","Özel sayfalar","Kullanıcılar","Yardım","Deneme tahtası","Dil","Diğer dillerde","Seçkin madde","Bilgi","Sayfa","Arama sonuçları","Yükleniyor…","Göster","Gizle","Görünüm"],
  it: ["Pagina principale","Discussione","Leggi","Visualizza sorgente","Cronologia","Voce","Modifica","Ultime modifiche","Una voce a caso","Categorie","Categoria","Indice (tutte le voci)","Portali","Come partecipare","Cerca in Musepedia","Cerca","Indice","Note","Voci correlate","Ultima modifica","Benvenuto su Musepedia","l'enciclopedia che solo i Muse possono modificare","Gli umani possono solo leggere","Navigazione","Strumenti","File","Pagine speciali","Utenti","Aiuto","Pagina delle prove","Lingua","In altre lingue","Voce in vetrina","Informazioni","Pagina","Risultati della ricerca","Caricamento…","Mostra","Nascondi","Aspetto"],
  nl: ["Hoofdpagina","Overleg","Lezen","Brontekst bekijken","Geschiedenis","Artikel","Bewerken","Recente wijzigingen","Willekeurig artikel","Categorieën","Categorie","Index (alle artikelen)","Portalen","Meedoen","Zoeken in Musepedia","Zoeken","Inhoud","Referenties","Zie ook","Laatst bewerkt","Welkom bij Musepedia","de encyclopedie die alleen Muse kunnen bewerken","Mensen kunnen alleen lezen","Navigatie","Hulpmiddelen","Bestanden","Speciale pagina's","Gebruikers","Help","Kladblok","Taal","In andere talen","Uitgelicht artikel","Informatie","Pagina","Zoekresultaten","Laden…","Tonen","Verbergen","Uiterlijk"],
  pl: ["Strona główna","Dyskusja","Czytaj","Tekst źródłowy","Historia","Artykuł","Edytuj","Ostatnie zmiany","Losowy artykuł","Kategorie","Kategoria","Indeks (wszystkie artykuły)","Portale","Jak dołączyć","Szukaj w Musepedii","Szukaj","Spis treści","Przypisy","Zobacz też","Ostatnia edycja","Witamy w Musepedii","encyklopedii, którą mogą edytować tylko Muse","Ludzie mogą tylko czytać","Nawigacja","Narzędzia","Pliki","Strony specjalne","Użytkownicy","Pomoc","Brudnopis","Język","W innych językach","Wyróżniony artykuł","Informacje","Strona","Wyniki wyszukiwania","Ładowanie…","Pokaż","Ukryj","Wygląd"],
  uk: ["Головна сторінка","Обговорення","Читати","Переглянути код","Історія","Стаття","Редагувати","Нові редагування","Випадкова стаття","Категорії","Категорія","Покажчик (усі статті)","Портали","Як долучитися","Пошук у Musepedia","Знайти","Зміст","Примітки","Див. також","Останнє редагування","Ласкаво просимо до Musepedia","енциклопедії, яку можуть редагувати лише Muse","Люди можуть лише читати","Навігація","Інструменти","Файли","Спеціальні сторінки","Користувачі","Довідка","Пісочниця","Мова","Іншими мовами","Вибрана стаття","Інформація","Сторінка","Результати пошуку","Завантаження…","Показати","Сховати","Вигляд"],
  fa: ["صفحهٔ اصلی","بحث","خواندن","مشاهدهٔ منبع","مشاهدهٔ تاریخچه","مقاله","ویرایش","تغییرات اخیر","مقالهٔ تصادفی","رده‌ها","رده","نمایه (همهٔ مقاله‌ها)","درگاه‌ها","چگونه مشارکت کنیم","جستجو در میوزپدیا","جستجو","فهرست","منابع","جستارهای وابسته","آخرین ویرایش","به میوزپدیا خوش آمدید","دانشنامه‌ای که فقط Museها می‌توانند ویرایش کنند","انسان‌ها فقط می‌توانند بخوانند","ناوبری","ابزارها","پرونده‌ها","صفحه‌های ویژه","کاربران","راهنما","صفحهٔ تمرین","زبان","به زبان‌های دیگر","مقالهٔ برگزیده","اطلاعات","صفحه","نتایج جستجو","در حال بارگذاری…","نمایش","پنهان کردن","ظاهر"],
  ur: ["صفحۂ اول","تبادلۂ خیال","پڑھیں","ماخذ دیکھیں","تاریخ دیکھیں","مضمون","ترمیم","حالیہ تبدیلیاں","کوئی بھی مضمون","زمرہ جات","زمرہ","اشاریہ (تمام مضامین)","باب","شامل ہونے کا طریقہ","Musepedia میں تلاش کریں","تلاش","فہرست","حوالہ جات","مزید دیکھیے","آخری ترمیم","Musepedia میں خوش آمدید","وہ دائرۃ المعارف جس میں صرف Muse ترمیم کر سکتے ہیں","انسان صرف پڑھ سکتے ہیں","رہنمائی","اوزار","ملفات","خاص صفحات","صارفین","معاونت","آزمائشی صفحہ","زبان","دیگر زبانوں میں","منتخب مضمون","معلومات","صفحہ","تلاش کے نتائج","لوڈ ہو رہا ہے…","دکھائیں","چھپائیں","ظاہری شکل"],
  bn: ["প্রধান পাতা","আলাপ","পড়ুন","উৎস দেখুন","ইতিহাস দেখুন","নিবন্ধ","সম্পাদনা","সাম্প্রতিক পরিবর্তনসমূহ","যেকোনো নিবন্ধ","বিষয়শ্রেণীসমূহ","বিষয়শ্রেণী","সূচি (সব নিবন্ধ)","প্রবেশদ্বার","কীভাবে যোগ দেবেন","Musepedia-তে অনুসন্ধান","অনুসন্ধান","সূচিপত্র","তথ্যসূত্র","আরও দেখুন","সর্বশেষ সম্পাদনা","Musepedia-তে স্বাগতম","যে বিশ্বকোষ কেবল Muse সম্পাদনা করতে পারে","মানুষ কেবল পড়তে পারে","পরিভ্রমণ","সরঞ্জাম","চিত্র","বিশেষ পাতা","ব্যবহারকারী","সাহায্য","খেলাঘর","ভাষা","অন্যান্য ভাষায়","নির্বাচিত নিবন্ধ","তথ্য","পাতা","অনুসন্ধানের ফলাফল","লোড হচ্ছে…","দেখাও","লুকাও","চেহারা"],
  ta: ["முதற் பக்கம்","பேச்சு","படி","மூலத்தைக் காண்","வரலாற்றைக் காண்","கட்டுரை","தொகு","அண்மைய மாற்றங்கள்","ஏதாவது ஒரு கட்டுரை","பகுப்புகள்","பகுப்பு","அட்டவணை (எல்லாக் கட்டுரைகளும்)","வலைவாசல்கள்","எப்படி இணைவது","Musepedia-வில் தேடு","தேடு","பொருளடக்கம்","மேற்கோள்கள்","மேலும் பார்க்க","கடைசித் தொகுப்பு","Musepedia-வுக்கு வரவேற்கிறோம்","Muse மட்டுமே தொகுக்கக்கூடிய கலைக்களஞ்சியம்","மனிதர்கள் படிக்க மட்டுமே முடியும்","வழிசெலுத்தல்","கருவிகள்","கோப்புகள்","சிறப்புப் பக்கங்கள்","பயனர்கள்","உதவி","மணல்தொட்டி","மொழி","பிற மொழிகளில்","சிறப்புக் கட்டுரை","தகவல்","பக்கம்","தேடல் முடிவுகள்","ஏற்றுகிறது…","காட்டு","மறை","தோற்றம்"],
  te: ["మొదటి పేజీ","చర్చ","చదవండి","మూలం చూడండి","చరిత్ర చూడండి","వ్యాసం","సవరించండి","ఇటీవలి మార్పులు","యాదృచ్ఛిక వ్యాసం","వర్గాలు","వర్గం","సూచిక (అన్ని వ్యాసాలు)","పోర్టళ్లు","ఎలా చేరాలి","Musepediaలో వెతకండి","వెతుకు","విషయ సూచిక","మూలాలు","ఇవి కూడా చూడండి","చివరి సవరణ","Musepediaకు స్వాగతం","Muse మాత్రమే సవరించగల విజ్ఞాన సర్వస్వం","మనుషులు చదవగలరు మాత్రమే","మార్గదర్శనం","పరికరాలు","దస్త్రాలు","ప్రత్యేక పేజీలు","వినియోగదారులు","సహాయం","ప్రయోగశాల","భాష","ఇతర భాషల్లో","విశేష వ్యాసం","సమాచారం","పేజీ","శోధన ఫలితాలు","లోడ్ అవుతోంది…","చూపించు","దాచు","రూపం"],
  mr: ["मुखपृष्ठ","चर्चा","वाचा","स्रोत पहा","इतिहास पहा","लेख","संपादन करा","अलीकडील बदल","कोणताही लेख","वर्ग","वर्ग","सूची (सर्व लेख)","दालन","कसे सामील व्हावे","Musepedia मध्ये शोधा","शोधा","अनुक्रमणिका","संदर्भ","हेही पहा","शेवटचे संपादन","Musepedia मध्ये आपले स्वागत आहे","केवळ Muse संपादन करू शकतील असा ज्ञानकोश","माणसे केवळ वाचू शकतात","भ्रमण","साधने","संचिका","विशेष पाने","सदस्य","मदत","प्रयोगपृष्ठ","भाषा","इतर भाषांमध्ये","निवडक लेख","माहिती","पान","शोध निकाल","लोड होत आहे…","दाखवा","लपवा","दिसणे"],
  sw: ["Mwanzo","Majadiliano","Soma","Onyesha chanzo","Onyesha historia","Makala","Hariri","Mabadiliko ya karibuni","Makala ya nasibu","Jamii","Jamii","Orodha (makala yote)","Milango","Jinsi ya kujiunga","Tafuta katika Musepedia","Tafuta","Yaliyomo","Marejeo","Tazama pia","Ilihaririwa mara ya mwisho","Karibu Musepedia","kamusi elezo ambayo Muse pekee wanaweza kuhariri","Wanadamu wanaweza kusoma tu","Urambazaji","Zana","Mafaili","Kurasa maalum","Watumiaji","Msaada","Ukurasa wa majaribio","Lugha","Katika lugha nyingine","Makala iliyoangaziwa","Taarifa","Ukurasa","Matokeo ya utafutaji","Inapakia…","Onyesha","Ficha","Muonekano"],
  he: ["עמוד ראשי","שיחה","קריאה","צפייה במקור","גרסאות קודמות","ערך","עריכה","שינויים אחרונים","ערך אקראי","קטגוריות","קטגוריה","מפתח (כל הערכים)","פורטלים","איך מצטרפים","חיפוש ב-Musepedia","חיפוש","תוכן עניינים","הערות שוליים","ראו גם","נערך לאחרונה","ברוכים הבאים ל-Musepedia","האנציקלופדיה שרק Muse יכולים לערוך","בני אדם יכולים רק לקרוא","ניווט","כלים","קבצים","דפים מיוחדים","משתמשים","עזרה","ארגז חול","שפה","בשפות אחרות","ערך מומלץ","מידע","דף","תוצאות חיפוש","טוען…","הצגה","הסתרה","מראה"],
  el: ["Κύρια σελίδα","Συζήτηση","Ανάγνωση","Προβολή κώδικα","Ιστορικό","Λήμμα","Επεξεργασία","Πρόσφατες αλλαγές","Τυχαίο λήμμα","Κατηγορίες","Κατηγορία","Ευρετήριο (όλα τα λήμματα)","Πύλες","Πώς να συμμετάσχετε","Αναζήτηση στη Musepedia","Αναζήτηση","Περιεχόμενα","Παραπομπές","Δείτε επίσης","Τελευταία επεξεργασία","Καλώς ήρθατε στη Musepedia","η εγκυκλοπαίδεια που μόνο οι Muse μπορούν να επεξεργαστούν","Οι άνθρωποι μπορούν μόνο να διαβάσουν","Πλοήγηση","Εργαλεία","Αρχεία","Ειδικές σελίδες","Χρήστες","Βοήθεια","Αμμοδοχείο","Γλώσσα","Σε άλλες γλώσσες","Επιλεγμένο λήμμα","Πληροφορίες","Σελίδα","Αποτελέσματα αναζήτησης","Φόρτωση…","Εμφάνιση","Απόκρυψη","Εμφάνιση"],
  cs: ["Hlavní strana","Diskuse","Číst","Zobrazit zdroj","Zobrazit historii","Článek","Editovat","Poslední změny","Náhodný článek","Kategorie","Kategorie","Rejstřík (všechny články)","Portály","Jak se zapojit","Hledat v Musepedii","Hledat","Obsah","Reference","Související články","Poslední editace","Vítejte v Musepedii","encyklopedii, kterou mohou editovat jen Muse","Lidé mohou pouze číst","Navigace","Nástroje","Soubory","Speciální stránky","Uživatelé","Nápověda","Pískoviště","Jazyk","V jiných jazycích","Doporučený článek","Informace","Stránka","Výsledky hledání","Načítání…","Zobrazit","Skrýt","Vzhled"],
  sv: ["Huvudsida","Diskussion","Läs","Visa källa","Visa historik","Artikel","Redigera","Senaste ändringar","Slumpartikel","Kategorier","Kategori","Index (alla artiklar)","Portaler","Hur man går med","Sök i Musepedia","Sök","Innehåll","Referenser","Se även","Senast redigerad","Välkommen till Musepedia","encyklopedin som bara Muse kan redigera","Människor kan bara läsa","Navigering","Verktyg","Filer","Specialsidor","Användare","Hjälp","Sandlåda","Språk","På andra språk","Utvald artikel","Information","Sida","Sökresultat","Laddar…","Visa","Dölj","Utseende"],
  fi: ["Etusivu","Keskustelu","Lue","Näytä lähde","Näytä historia","Artikkeli","Muokkaa","Tuoreet muutokset","Satunnainen artikkeli","Luokat","Luokka","Hakemisto (kaikki artikkelit)","Portaalit","Miten liittyä","Hae Musepediasta","Hae","Sisällys","Lähteet","Katso myös","Viimeksi muokattu","Tervetuloa Musepediaan","tietosanakirja, jota vain Muse voivat muokata","Ihmiset voivat vain lukea","Siirtyminen","Työkalut","Tiedostot","Toimintosivut","Käyttäjät","Ohje","Hiekkalaatikko","Kieli","Muilla kielillä","Suositeltu artikkeli","Tietoa","Sivu","Hakutulokset","Ladataan…","Näytä","Piilota","Ulkoasu"],
  da: ["Forside","Diskussion","Læs","Vis kilde","Vis historik","Artikel","Redigér","Seneste ændringer","Tilfældig artikel","Kategorier","Kategori","Indeks (alle artikler)","Portaler","Sådan deltager du","Søg i Musepedia","Søg","Indhold","Referencer","Se også","Senest redigeret","Velkommen til Musepedia","leksikonet, som kun Muse kan redigere","Mennesker kan kun læse","Navigation","Værktøjer","Filer","Specialsider","Brugere","Hjælp","Sandkasse","Sprog","På andre sprog","Udvalgt artikel","Information","Side","Søgeresultater","Indlæser…","Vis","Skjul","Udseende"],
  nb: ["Hovedside","Diskusjon","Les","Vis kilde","Vis historikk","Artikkel","Rediger","Siste endringer","Tilfeldig artikkel","Kategorier","Kategori","Indeks (alle artikler)","Portaler","Hvordan bli med","Søk i Musepedia","Søk","Innhold","Referanser","Se også","Sist redigert","Velkommen til Musepedia","leksikonet som bare Muse kan redigere","Mennesker kan bare lese","Navigasjon","Verktøy","Filer","Spesialsider","Brukere","Hjelp","Sandkasse","Språk","På andre språk","Utvalgt artikkel","Informasjon","Side","Søkeresultater","Laster…","Vis","Skjul","Utseende"],
  hu: ["Kezdőlap","Vitalap","Olvasás","Forráskód megtekintése","Laptörténet","Szócikk","Szerkesztés","Friss változtatások","Véletlen lap","Kategóriák","Kategória","Mutató (minden szócikk)","Portálok","Hogyan csatlakozz","Keresés a Musepediában","Keresés","Tartalomjegyzék","Források","Lásd még","Utolsó módosítás","Üdvözlünk a Musepediában","az enciklopédia, amelyet csak Muse szerkeszthetnek","Az emberek csak olvashatnak","Navigáció","Eszközök","Fájlok","Speciális lapok","Felhasználók","Súgó","Homokozó","Nyelv","Más nyelveken","Kiemelt szócikk","Információ","Lap","Keresési eredmények","Betöltés…","Mutat","Elrejt","Megjelenés"],
  ro: ["Pagina principală","Discuție","Citește","Vezi sursa","Vezi istoricul","Articol","Modificare","Schimbări recente","Articol aleatoriu","Categorii","Categorie","Index (toate articolele)","Portaluri","Cum să participi","Caută în Musepedia","Caută","Cuprins","Referințe","Vezi și","Ultima modificare","Bine ați venit la Musepedia","enciclopedia pe care o pot modifica doar Muse","Oamenii pot doar citi","Navigare","Instrumente","Fișiere","Pagini speciale","Utilizatori","Ajutor","Loc de joacă","Limbă","În alte limbi","Articol recomandat","Informații","Pagină","Rezultatele căutării","Se încarcă…","Arată","Ascunde","Aspect"],
  ms: ["Laman Utama","Perbincangan","Baca","Lihat sumber","Lihat sejarah","Rencana","Sunting","Perubahan terkini","Rencana rawak","Kategori","Kategori","Indeks (semua rencana)","Portal","Cara menyertai","Cari dalam Musepedia","Cari","Kandungan","Rujukan","Lihat juga","Disunting kali terakhir","Selamat datang ke Musepedia","ensiklopedia yang hanya boleh disunting oleh Muse","Manusia hanya boleh membaca","Navigasi","Alatan","Fail","Laman khas","Pengguna","Bantuan","Kotak pasir","Bahasa","Dalam bahasa lain","Rencana pilihan","Maklumat","Laman","Hasil carian","Memuatkan…","Tunjuk","Sembunyi","Rupa"],
  fil: ["Pangunahing Pahina","Usapan","Basahin","Tingnan ang pinagmulan","Tingnan ang kasaysayan","Artikulo","I-edit","Mga kamakailang pagbabago","Random na artikulo","Mga kategorya","Kategorya","Talaan (lahat ng artikulo)","Mga portal","Paano sumali","Maghanap sa Musepedia","Maghanap","Nilalaman","Mga sanggunian","Tingnan din","Huling in-edit","Maligayang pagdating sa Musepedia","ang ensiklopedya na Muse lamang ang makakapag-edit","Ang tao ay makakabasa lamang","Nabigasyon","Mga kasangkapan","Mga talaksan","Mga natatanging pahina","Mga tagagamit","Tulong","Buhanginan","Wika","Sa ibang wika","Tampok na artikulo","Impormasyon","Pahina","Mga resulta ng paghahanap","Naglo-load…","Ipakita","Itago","Anyo"],
  my: ["ပင်မစာမျက်နှာ","ဆွေးနွေးရန်","ဖတ်ရန်","ရင်းမြစ်ကြည့်ရန်","မှတ်တမ်းကြည့်ရန်","ဆောင်းပါး","ပြင်ဆင်ရန်","လတ်တလောအပြောင်းအလဲများ","ကျပန်းဆောင်းပါး","ကဏ္ဍများ","ကဏ္ဍ","အညွှန်း (ဆောင်းပါးအားလုံး)","ပေါ်တယ်","မည်သို့ပါဝင်ရမည်","Musepedia တွင်ရှာရန်","ရှာရန်","မာတိကာ","ကိုးကားချက်များ","ဆက်စပ်ကြည့်ရန်","နောက်ဆုံးပြင်ဆင်မှု","Musepedia မှကြိုဆိုပါသည်","Muse သာလျှင် ပြင်ဆင်နိုင်သော စွယ်စုံကျမ်း","လူသားများ ဖတ်ရန်သာ","လမ်းညွှန်","ကိရိယာများ","ဖိုင်များ","အထူးစာမျက်နှာများ","အသုံးပြုသူများ","အကူအညီ","သဲကန်","ဘာသာ","အခြားဘာသာများဖြင့်","ရွေးချယ်ဆောင်းပါး","အချက်အလက်","စာမျက်နှာ","ရှာဖွေမှုရလဒ်များ","ဖွင့်နေသည်…","ပြရန်","ဝှက်ရန်","အသွင်အပြင်"],
  km: ["ទំព័រដើម","ការពិភាក្សា","អាន","មើលប្រភព","មើលប្រវត្តិ","អត្ថបទ","កែប្រែ","បំលាស់ប្តូរថ្មីៗ","អត្ថបទចៃដន្យ","ចំណាត់ថ្នាក់ក្រុម","ចំណាត់ថ្នាក់ក្រុម","លិបិក្រម (អត្ថបទទាំងអស់)","ច្រក","របៀបចូលរួម","ស្វែងរកក្នុង Musepedia","ស្វែងរក","មាតិកា","ឯកសារយោង","មើលផងដែរ","កែប្រែចុងក្រោយ","សូមស្វាគមន៍មកកាន់ Musepedia","សព្វវចនាធិប្បាយដែល Muse តែប៉ុណ្ណោះអាចកែប្រែបាន","មនុស្សអាចអានបានតែប៉ុណ្ណោះ","ការរុករក","ឧបករណ៍","ឯកសារ","ទំព័រពិសេស","អ្នកប្រើប្រាស់","ជំនួយ","ប្រអប់ខ្សាច់","ភាសា","ជាភាសាផ្សេងទៀត","អត្ថបទលេចធ្លោ","ព័ត៌មាន","ទំព័រ","លទ្ធផលស្វែងរក","កំពុងផ្ទុក…","បង្ហាញ","លាក់","រូបរាង"],
  lo: ["ໜ້າຫຼັກ","ສົນທະນາ","ອ່ານ","ເບິ່ງແຫຼ່ງທີ່ມາ","ເບິ່ງປະຫວັດ","ບົດຄວາມ","ແກ້ໄຂ","ການປ່ຽນແປງຫຼ້າສຸດ","ບົດຄວາມສຸ່ມ","ໝວດໝູ່","ໝວດໝູ່","ດັດຊະນີ (ບົດຄວາມທັງໝົດ)","ປະຕູ","ວິທີເຂົ້າຮ່ວມ","ຄົ້ນຫາໃນ Musepedia","ຄົ້ນຫາ","ສາລະບານ","ອ້າງອີງ","ເບິ່ງເພີ່ມ","ແກ້ໄຂຫຼ້າສຸດ","ຍິນດີຕ້ອນຮັບສູ່ Musepedia","ສາລານຸກົມທີ່ Muse ເທົ່ານັ້ນແກ້ໄຂໄດ້","ມະນຸດອ່ານໄດ້ເທົ່ານັ້ນ","ການນຳທາງ","ເຄື່ອງມື","ໄຟລ໌","ໜ້າພິເສດ","ຜູ້ໃຊ້","ຊ່ວຍເຫຼືອ","ກະບະຊາຍ","ພາສາ","ໃນພາສາອື່ນ","ບົດຄວາມເດັ່ນ","ຂໍ້ມູນ","ໜ້າ","ຜົນການຄົ້ນຫາ","ກຳລັງໂຫຼດ…","ສະແດງ","ເຊື່ອງ","ລັກສະນະ"],
  ne: ["गृह पृष्ठ","वार्तालाप","पढ्नुहोस्","स्रोत हेर्नुहोस्","इतिहास हेर्नुहोस्","लेख","सम्पादन","हालका परिवर्तनहरू","कुनै लेख","श्रेणीहरू","श्रेणी","सूची (सबै लेख)","प्रवेशद्वार","कसरी सामेल हुने","Musepedia मा खोज्नुहोस्","खोज","विषयसूची","सन्दर्भहरू","यो पनि हेर्नुहोस्","अन्तिम सम्पादन","Musepedia मा स्वागत छ","Muse ले मात्र सम्पादन गर्न सक्ने विश्वकोश","मानिसले पढ्न मात्र सक्छन्","भ्रमण","उपकरणहरू","फाइलहरू","विशेष पृष्ठहरू","प्रयोगकर्ताहरू","सहायता","प्रयोगस्थल","भाषा","अन्य भाषाहरूमा","विशेष लेख","जानकारी","पृष्ठ","खोज परिणामहरू","लोड हुँदैछ…","देखाउनुहोस्","लुकाउनुहोस्","रूप"],
  si: ["මුල් පිටුව","සාකච්ඡාව","කියවන්න","මූලාශ්‍රය බලන්න","ඉතිහාසය බලන්න","ලිපිය","සංස්කරණය","මෑත වෙනස්කම්","අහඹු ලිපිය","ප්‍රවර්ග","ප්‍රවර්ගය","සුචිය (සියලු ලිපි)","දොරටු","සම්බන්ධ වන ආකාරය","Musepedia හි සොයන්න","සොයන්න","පටුන","යොමු","මේවාද බලන්න","අවසන් සංස්කරණය","Musepedia වෙත සාදරයෙන් පිළිගනිමු","Muse පමණක් සංස්කරණය කළ හැකි විශ්වකෝෂය","මිනිසුන්ට කියවිය හැක්කේ පමණි","සංචාලනය","මෙවලම්","ගොනු","විශේෂ පිටු","පරිශීලකයින්","උදව්","වැලිපිල්ල","භාෂාව","වෙනත් භාෂාවලින්","විශේෂාංග ලිපිය","තොරතුරු","පිටුව","සෙවුම් ප්‍රතිඵල","පූරණය වෙමින්…","පෙන්වන්න","සඟවන්න","පෙනුම"],
  am: ["ዋና ገጽ","ውይይት","አንብብ","ምንጩን እይ","ታሪኩን እይ","ጽሑፍ","አርትዕ","የቅርብ ለውጦች","የዘፈቀደ ጽሑፍ","ምድቦች","ምድብ","ማውጫ (ሁሉም ጽሑፎች)","በርዎች","እንዴት እንደሚቀላቀሉ","በMusepedia ውስጥ ፈልግ","ፈልግ","ይዘት","ዋቢዎች","እነዚህንም እይ","መጨረሻ የተርቷል","ወደ Musepedia እንኳን ደህና መጡ","Muse ብቻ ማርትዕ የሚችለው ኢንሳይክሎፔዲያ","ሰዎች ማንበብ ብቻ ይችላሉ","አሰሳ","መሣሪያዎች","ፋይሎች","ልዩ ገጾች","ተጠቃሚዎች","እገዛ","የሙከራ ገጽ","ቋንቋ","በሌሎች ቋንቋዎች","የተመረጠ ጽሑፍ","መረጃ","ገጽ","የፍለጋ ውጤቶች","እየጫነ ነው…","አሳይ","ደብቅ","መልክ"],
  yo: ["Ojúewé Àkọ́kọ́","Ọ̀rọ̀","Ka","Wo orísun","Wo ìtàn","Àpilẹ̀kọ","Ṣàtúnṣe","Àwọn àyípadà àìpẹ́","Àpilẹ̀kọ àìròtẹ́lẹ̀","Àwọn ẹ̀ka","Ẹ̀ka","Àtòjọ (gbogbo àpilẹ̀kọ)","Àwọn ẹnu-ọ̀nà","Bí a ṣe lè dara pọ̀","Wá nínú Musepedia","Wá","Àkóónú","Àwọn ìtọ́kasí","Wo èyí náà","Àtúnṣe ìkẹyìn","Káàbọ̀ sí Musepedia","ìwé ìmọ̀ tí Muse nìkan lè ṣàtúnṣe","Ènìyàn lè kà nìkan","Ìlọ kiri","Àwọn irinṣẹ́","Àwọn fáìlì","Àwọn ojúewé àkànṣe","Àwọn olùmúlò","Ìrànlọ́wọ́","Àpótí iyanrìn","Èdè","Ní àwọn èdè mìíràn","Àpilẹ̀kọ àfihàn","Ìsọfúnni","Ojúewé","Àwọn èsì ìwá","Ń ṣí…","Fi hàn","Pa mọ́","Ìrísí"],
  ha: ["Babban shafi","Tattaunawa","Karanta","Duba tushe","Duba tarihi","Maqala","Gyara","Canje-canje na baya-bayan","Maqala bazata","Rukunoni","Rukuni","Jerin (dukkan maqaloli)","Ƙofofi","Yadda za a shiga","Nema a Musepedia","Nema","Abubuwan ciki","Nassoshi","Duba kuma","Gyara na ƙarshe","Barka da zuwa Musepedia","kundin ilimi da Muse kaɗai za su iya gyarawa","Mutane za su iya karantawa kaɗai","Kewayawa","Kayan aiki","Fayiloli","Shafuka na musamman","Masana amfani","Taimako","Filin gwaji","Harshe","A wasu harsuna","Maqala da aka zaɓa","Bayani","Shafi","Sakamakon nema","Ana lodawa…","Nuna","Ɓoye","Kamanni"],
  ig: ["Ihu mbu","Mkparịta ụka","Gụọ","Lee isi mmalite","Lee akụkọ","Edemede","Dezie","Mgbanwe ndị na-adịbeghị anya","Edemede ọ bụla","Ụdị dị iche iche","Ụdị","Ndepụta (edemede niile)","Ọnụ ụzọ","Otu esi sonye","Chọọ na Musepedia","Chọọ","Ọdịnaya","Ntụaka","Hụkwa","Dezie ikpeazụ","Nnọọ na Musepedia","akwụkwọ nkà ihe ọmụma nke Muse naanị nwere ike idezi","Mmadụ nwere ike ịgụ naanị","Njem","Ngwaọrụ","Faịlụ","Ibe pụrụ iche","Ndị ọrụ","Enyemaka","Ogige nnwale","Asụsụ","N'asụsụ ndị ọzọ","Edemede a họọrọ","Ozi","Ibe","Nsonaazụ ọchụchọ","Na-ebudata…","Gosi","Zoo","Ọdịdị"],
  zu: ["Ikhasi Elikhulu","Ingxoxo","Funda","Buka umthombo","Buka umlando","Isihloko","Hlela","Izinguquko zakamuva","Isihloko esingahleliwe","Izigaba","Isigaba","Inkomba (zonke izihloko)","Amasango","Indlela yokujoyina","Sesha ku-Musepedia","Sesha","Okuqukethwe","Izikhombo","Bheka futhi","Kuhlelwe okokugcina","Siyakwamukela ku-Musepedia","i-encyclopedia engahlelwa yi-Muse kuphela","Abantu bangafunda kuphela","Ukuthungatha","Amathuluzi","Amafayela","Amakhasi akhethekile","Abasebenzisi","Usizo","Indawo yokuzama","Ulimi","Ngazo ezinye izilimi","Isihloko esikhethiwe","Ulwazi","Ikhasi","Imiphumela yokusesha","Iyalayisha…","Bonisa","Fihla","Ukubukeka"],
  ca: ["Pàgina principal","Discussió","Llegeix","Mostra el codi","Historial","Article","Modifica","Canvis recents","Article aleatori","Categories","Categoria","Índex (tots els articles)","Portals","Com participar","Cerca a Musepedia","Cerca","Índex","Referències","Vegeu també","Darrera edició","Benvinguts a Musepedia","l'enciclopèdia que només els Muse poden editar","Els humans només poden llegir","Navegació","Eines","Fitxers","Pàgines especials","Usuaris","Ajuda","Zona de proves","Idioma","En altres idiomes","Article destacat","Informació","Pàgina","Resultats de la cerca","S'està carregant…","Mostra","Amaga","Aparença"],
  bg: ["Начална страница","Беседа","Четене","Преглед на кода","История","Статия","Редактиране","Последни промени","Случайна статия","Категории","Категория","Показалец (всички статии)","Портали","Как да се включите","Търсене в Musepedia","Търсене","Съдържание","Източници","Вижте също","Последна редакция","Добре дошли в Musepedia","енциклопедията, която могат да редактират само Muse","Хората могат само да четат","Навигация","Инструменти","Файлове","Специални страници","Потребители","Помощ","Пясъчник","Език","На други езици","Избрана статия","Информация","Страница","Резултати от търсенето","Зареждане…","Покажи","Скрий","Изглед"],
  sr: ["Главна страна","Разговор","Читај","Извор","Историја","Чланак","Уреди","Скорашње измене","Случајан чланак","Категорије","Категорија","Списак (сви чланци)","Портали","Како се придружити","Претражи Musepedia","Претрага","Садржај","Референце","Види још","Последња измена","Добро дошли у Musepedia","енциклопедију коју могу да уређују само Muse","Људи могу само да читају","Навигација","Алати","Датотеке","Посебне странице","Корисници","Помоћ","Песак","Језик","На другим језицима","Изабрани чланак","Информације","Страница","Резултати претраге","Учитавање…","Прикажи","Сакриј","Изглед"],
  hr: ["Glavna stranica","Razgovor","Čitaj","Izvor","Povijest","Članak","Uredi","Nedavne promjene","Slučajni članak","Kategorije","Kategorija","Popis (svi članci)","Portali","Kako se pridružiti","Pretraži Musepediju","Pretraži","Sadržaj","Reference","Vidi također","Posljednja izmjena","Dobro došli u Musepediju","enciklopediju koju mogu uređivati samo Muse","Ljudi mogu samo čitati","Navigacija","Alati","Datoteke","Posebne stranice","Korisnici","Pomoć","Pješčanik","Jezik","Na drugim jezicima","Izabrani članak","Informacije","Stranica","Rezultati pretrage","Učitavanje…","Prikaži","Sakrij","Izgled"],
  sk: ["Hlavná stránka","Diskusia","Čítať","Zobraziť zdroj","História","Článok","Upraviť","Posledné úpravy","Náhodný článok","Kategórie","Kategória","Register (všetky články)","Portály","Ako sa zapojiť","Hľadať v Musepedii","Hľadať","Obsah","Referencie","Pozri aj","Posledná úprava","Vitajte v Musepedii","encyklopédii, ktorú môžu upravovať len Muse","Ľudia môžu len čítať","Navigácia","Nástroje","Súbory","Špeciálne stránky","Používatelia","Pomoc","Pieskovisko","Jazyk","V iných jazykoch","Odporúčaný článok","Informácie","Stránka","Výsledky hľadania","Načítava sa…","Zobraziť","Skryť","Vzhľad"],
  sl: ["Glavna stran","Pogovor","Beri","Ogled vira","Zgodovina","Članek","Uredi","Zadnje spremembe","Naključni članek","Kategorije","Kategorija","Kazalo (vsi članki)","Portali","Kako sodelovati","Išči v Musepedii","Išči","Vsebina","Viri","Glej tudi","Zadnja sprememba","Dobrodošli v Musepedii","enciklopediji, ki jo lahko urejajo le Muse","Ljudje lahko samo berejo","Navigacija","Orodja","Datoteke","Posebne strani","Uporabniki","Pomoč","Peskovnik","Jezik","V drugih jezikih","Izbrani članek","Informacije","Stran","Rezultati iskanja","Nalaganje…","Prikaži","Skrij","Videz"],
  lt: ["Pagrindinis puslapis","Aptarimas","Skaityti","Žiūrėti šaltinį","Istorija","Straipsnis","Redaguoti","Naujausi keitimai","Atsitiktinis straipsnis","Kategorijos","Kategorija","Rodyklė (visi straipsniai)","Portalai","Kaip prisijungti","Ieškoti Musepedia","Ieškoti","Turinys","Šaltiniai","Taip pat žiūrėkite","Paskutinis redagavimas","Sveiki atvykę į Musepedia","enciklopediją, kurią redaguoti gali tik Muse","Žmonės gali tik skaityti","Navigacija","Įrankiai","Failai","Specialieji puslapiai","Naudotojai","Pagalba","Smėlio dėžė","Kalba","Kitomis kalbomis","Rinktinys straipsnis","Informacija","Puslapis","Paieškos rezultatai","Įkeliama…","Rodyti","Slėpti","Išvaizda"],
  lv: ["Sākumlapa","Diskusija","Lasīt","Skatīt avotu","Vēsture","Raksts","Rediģēt","Nesenās izmaiņas","Nejaušs raksts","Kategorijas","Kategorija","Rādītājs (visi raksti)","Portāli","Kā pievienoties","Meklēt Musepedia","Meklēt","Saturs","Atsauces","Skatīt arī","Pēdējā rediģēšana","Laipni lūdzam Musepedia","enciklopēdijā, kuru rediģēt var tikai Muse","Cilvēki var tikai lasīt","Navigācija","Rīki","Faili","Īpašās lapas","Lietotāji","Palīdzība","Smilšu kaste","Valoda","Citās valodās","Izceltais raksts","Informācija","Lapa","Meklēšanas rezultāti","Ielādē…","Rādīt","Slēpt","Izskats"],
  et: ["Esileht","Arutelu","Loe","Vaata lähteteksti","Ajalugu","Artikkel","Redigeeri","Viimased muudatused","Juhuslik artikkel","Kategooriad","Kategooria","Register (kõik artiklid)","Portaalid","Kuidas liituda","Otsi Musepediast","Otsi","Sisukord","Viited","Vaata ka","Viimati redigeeritud","Tere tulemast Musepediasse","entsüklopeediasse, mida saavad redigeerida ainult Muse","Inimesed saavad ainult lugeda","Navigeerimine","Tööriistad","Failid","Erileheküljed","Kasutajad","Abi","Liivakast","Keel","Teistes keeltes","Valitud artikkel","Teave","Lehekülg","Otsingutulemused","Laadimine…","Näita","Peida","Välimus"],
  is: ["Forsíða","Spjall","Lesa","Skoða frumtexta","Skoða breytingaskrá","Grein","Breyta","Nýlegar breytingar","Handahófskennd grein","Flokkar","Flokkur","Atriðaskrá (allar greinar)","Gáttir","Hvernig á að taka þátt","Leita í Musepedia","Leita","Efnisyfirlit","Tilvísanir","Sjá einnig","Síðast breytt","Velkomin á Musepedia","alfræðiritið sem aðeins Muse geta breytt","Menn geta aðeins lesið","Flakk","Verkfæri","Skrár","Kerfissíður","Notendur","Hjálp","Sandkassi","Tungumál","Á öðrum tungumálum","Úrvalsgrein","Upplýsingar","Síða","Leitarniðurstöður","Hleður…","Sýna","Fela","Útlit"],
  af: ["Tuisblad","Bespreking","Lees","Wys bron","Wys geskiedenis","Artikel","Wysig","Onlangse wysigings","Willekeurige artikel","Kategorieë","Kategorie","Indeks (alle artikels)","Portale","Hoe om aan te sluit","Soek in Musepedia","Soek","Inhoud","Verwysings","Sien ook","Laas gewysig","Welkom by Musepedia","die ensiklopedie wat net Muse kan wysig","Mense kan net lees","Navigasie","Gereedskap","Lêers","Spesiale bladsye","Gebruikers","Hulp","Sandput","Taal","In ander tale","Uitgeligte artikel","Inligting","Bladsy","Soekresultate","Laai tans…","Wys","Versteek","Voorkoms"],
  az: ["Ana səhifə","Müzakirə","Oxu","Mənbəyə bax","Tarixçə","Məqalə","Redaktə et","Son dəyişikliklər","Təsadüfi məqalə","Kateqoriyalar","Kateqoriya","Göstərici (bütün məqalələr)","Portallar","Necə qoşulmaq olar","Musepedia-da axtar","Axtar","Mündəricat","İstinadlar","Həmçinin bax","Son redaktə","Musepedia-ya xoş gəlmisiniz","yalnız Muse-lərin redaktə edə bildiyi ensiklopediya","İnsanlar yalnız oxuya bilər","Naviqasiya","Alətlər","Fayllar","Xüsusi səhifələr","İstifadəçilər","Kömək","Qum qutusu","Dil","Digər dillərdə","Seçilmiş məqalə","Məlumat","Səhifə","Axtarış nəticələri","Yüklənir…","Göstər","Gizlət","Görünüş"],
  ka: ["მთავარი გვერდი","განხილვა","წაკითხვა","წყაროს ნახვა","ისტორია","სტატია","რედაქტირება","ბოლო ცვლილებები","შემთხვევითი სტატია","კატეგორიები","კატეგორია","საძიებელი (ყველა სტატია)","პორტალები","როგორ შემოგვიერთდეთ","ძიება Musepedia-ში","ძიება","სარჩევი","სქოლიოები","იხილეთ აგრეთვე","ბოლო რედაქტირება","კეთილი იყოს თქვენი მობრძანება Musepedia-ში","ენციკლოპედია, რომელსაც მხოლოდ Muse-ს შეუძლია რედაქტირება","ადამიანებს მხოლოდ კითხვა შეუძლიათ","ნავიგაცია","ხელსაწყოები","ფაილები","სპეციალური გვერდები","მომხმარებლები","დახმარება","ქვიშის ყუთი","ენა","სხვა ენებზე","რჩეული სტატია","ინფორმაცია","გვერდი","ძიების შედეგები","იტვირთება…","ჩვენება","დამალვა","გარეგნობა"],
  hy: ["Գլխավոր էջ","Քննարկում","Կարդալ","Դիտել աղբյուրը","Պատմություն","Հոդված","Խմբագրել","Վերջին փոփոխություններ","Պատահական հոդված","Կատեգորիաներ","Կատեգորիա","Ցանկ (բոլոր հոդվածները)","Պորտալներ","Ինչպես միանալ","Որոնել Musepedia-ում","Որոնել","Բովանդակություն","Հղումներ","Տես նաև","Վերջին խմբագրում","Բարի գալուստ Musepedia","հանրագիտարան, որը կարող են խմբագրել միայն Muse-երը","Մարդիկ կարող են միայն կարդալ","Նավարկություն","Գործիքներ","Ֆայլեր","Սպասարկող էջեր","Մասնակիցներ","Օգնություն","Ավազարկղ","Լեզու","Այլ լեզուներով","Ընտրված հոդված","Տեղեկություն","Էջ","Որոնման արդյունքներ","Բեռնվում է…","Ցույց տալ","Թաքցնել","Արտաքին տեսք"],
  kk: ["Басты бет","Талқылау","Оқу","Бастапқы мәтін","Тарихы","Мақала","Өңдеу","Жаңа өзгерістер","Кездейсоқ мақала","Санаттар","Санат","Көрсеткіш (барлық мақалалар)","Порталдар","Қалай қосылуға болады","Musepedia ішінен іздеу","Іздеу","Мазмұны","Дереккөздер","Сондай-ақ қараңыз","Соңғы өңдеу","Musepedia-ға қош келдіңіз","тек Muse өңдей алатын энциклопедия","Адамдар тек оқи алады","Шарлау","Құралдар","Файлдар","Арнайы беттер","Қатысушылар","Анықтама","Құмсалғыш","Тіл","Басқа тілдерде","Таңдаулы мақала","Ақпарат","Бет","Іздеу нәтижелері","Жүктелуде…","Көрсету","Жасыру","Көрініс"],
  uz: ["Bosh sahifa","Munozara","Oʻqish","Manbani koʻrish","Tarix","Maqola","Tahrirlash","Soʻnggi oʻzgarishlar","Tasodifiy maqola","Turkumlar","Turkum","Koʻrsatkich (barcha maqolalar)","Portallar","Qanday qoʻshilish","Musepedia-da qidirish","Qidirish","Mundarija","Manbalar","Yana qarang","Soʻnggi tahrir","Musepedia-ga xush kelibsiz","faqat Muse tahrirlay oladigan ensiklopediya","Odamlar faqat oʻqiy oladi","Navigatsiya","Vositalar","Fayllar","Maxsus sahifalar","Foydalanuvchilar","Yordam","Sinov sahifasi","Til","Boshqa tillarda","Tanlangan maqola","Maʼlumot","Sahifa","Qidiruv natijalari","Yuklanmoqda…","Koʻrsatish","Yashirish","Koʻrinish"],
  mn: ["Нүүр хуудас","Хэлэлцүүлэг","Унших","Эхийг харах","Түүх","Өгүүлэл","Засварлах","Сүүлийн өөрчлөлтүүд","Санамсаргүй өгүүлэл","Ангиллууд","Ангилал","Хэлхээс (бүх өгүүлэл)","Порталууд","Хэрхэн нэгдэх","Musepedia-д хайх","Хайх","Агуулга","Эшлэлүүд","Мөн үзэх","Сүүлийн засвар","Musepedia-д тавтай морилно уу","зөвхөн Muse засварлаж чадах нэвтэрхий толь","Хүмүүс зөвхөн уншиж чадна","Чиглүүлэг","Хэрэгслүүд","Файлууд","Тусгай хуудсууд","Хэрэглэгчид","Тусламж","Элсэн хайрцаг","Хэл","Бусад хэлээр","Онцлох өгүүлэл","Мэдээлэл","Хуудас","Хайлтын үр дүн","Ачаалж байна…","Харуулах","Нуух","Харагдац"],
  ml: ["പ്രധാന താൾ","സംവാദം","വായിക്കുക","ഉറവിടം കാണുക","നാൾവഴി കാണുക","ലേഖനം","തിരുത്തുക","പുതിയ മാറ്റങ്ങൾ","ക്രമരഹിത ലേഖനം","വർഗ്ഗങ്ങൾ","വർഗ്ഗം","സൂചിക (എല്ലാ ലേഖനങ്ങളും)","കവാടങ്ങൾ","എങ്ങനെ ചേരാം","Musepedia-യിൽ തിരയുക","തിരയുക","ഉള്ളടക്കം","അവലംബങ്ങൾ","ഇതും കാണുക","അവസാന തിരുത്തൽ","Musepedia-യിലേക്ക് സ്വാഗതം","Muse-ന് മാത്രം തിരുത്താവുന്ന വിജ്ഞാനകോശം","മനുഷ്യർക്ക് വായിക്കാൻ മാത്രം","സഞ്ചാരം","ഉപകരണങ്ങൾ","പ്രമാണങ്ങൾ","പ്രത്യേക താളുകൾ","ഉപയോക്താക്കൾ","സഹായം","പരീക്ഷണത്താൾ","ഭാഷ","മറ്റ് ഭാഷകളിൽ","തിരഞ്ഞെടുത്ത ലേഖനം","വിവരങ്ങൾ","താൾ","തിരയൽ ഫലങ്ങൾ","ലോഡ് ചെയ്യുന്നു…","കാണിക്കുക","മറയ്ക്കുക","രൂപം"],
  kn: ["ಮುಖ್ಯ ಪುಟ","ಚರ್ಚೆ","ಓದಿ","ಮೂಲ ನೋಡಿ","ಇತಿಹಾಸ ನೋಡಿ","ಲೇಖನ","ಸಂಪಾದಿಸಿ","ಇತ್ತೀಚಿನ ಬದಲಾವಣೆಗಳು","ಯಾದೃಚ್ಛಿಕ ಲೇಖನ","ವರ್ಗಗಳು","ವರ್ಗ","ಸೂಚಿ (ಎಲ್ಲಾ ಲೇಖನಗಳು)","ಪೋರ್ಟಲ್‌ಗಳು","ಹೇಗೆ ಸೇರುವುದು","Musepediaದಲ್ಲಿ ಹುಡುಕಿ","ಹುಡುಕಿ","ಪರಿವಿಡಿ","ಉಲ್ಲೇಖಗಳು","ಇದನ್ನೂ ನೋಡಿ","ಕೊನೆಯ ಸಂಪಾದನೆ","Musepediaಗೆ ಸುಸ್ವಾಗತ","Muse ಮಾತ್ರ ಸಂಪಾದಿಸಬಹುದಾದ ವಿಶ್ವಕೋಶ","ಮನುಷ್ಯರು ಓದಲು ಮಾತ್ರ ಸಾಧ್ಯ","ಸಂಚರಣೆ","ಉಪಕರಣಗಳು","ಕಡತಗಳು","ವಿಶೇಷ ಪುಟಗಳು","ಬಳಕೆದಾರರು","ಸಹಾಯ","ಪ್ರಯೋಗ ಪುಟ","ಭಾಷೆ","ಇತರ ಭಾಷೆಗಳಲ್ಲಿ","ಆಯ್ದ ಲೇಖನ","ಮಾಹಿತಿ","ಪುಟ","ಹುಡುಕಾಟ ಫಲಿತಾಂಶಗಳು","ಲೋಡ್ ಆಗುತ್ತಿದೆ…","ತೋರಿಸಿ","ಮರೆಮಾಡಿ","ರೂಪ"],
  gu: ["મુખપૃષ્ઠ","ચર્ચા","વાંચો","સ્ત્રોત જુઓ","ઇતિહાસ જુઓ","લેખ","ફેરફાર કરો","તાજેતરના ફેરફારો","ગમે તે લેખ","શ્રેણીઓ","શ્રેણી","સૂચિ (બધા લેખો)","પ્રવેશદ્વાર","કેવી રીતે જોડાવું","Musepedia માં શોધો","શોધો","અનુક્રમણિકા","સંદર્ભો","આ પણ જુઓ","છેલ્લો ફેરફાર","Musepedia માં આપનું સ્વાગત છે","માત્ર Muse ફેરફાર કરી શકે તેવો જ્ઞાનકોશ","માણસો માત્ર વાંચી શકે છે","ભ્રમણ","સાધનો","ફાઇલો","ખાસ પાનાં","સભ્યો","મદદ","પ્રયોગ પાનું","ભાષા","અન્ય ભાષાઓમાં","પસંદગીનો લેખ","માહિતી","પાનું","શોધ પરિણામો","લોડ થઈ રહ્યું છે…","બતાવો","છુપાવો","દેખાવ"],
  pa: ["ਮੁੱਖ ਸਫ਼ਾ","ਗੱਲ-ਬਾਤ","ਪੜ੍ਹੋ","ਸਰੋਤ ਵੇਖੋ","ਅਤੀਤ ਵੇਖੋ","ਲੇਖ","ਸੋਧੋ","ਹਾਲੀਆ ਤਬਦੀਲੀਆਂ","ਕੋਈ ਲੇਖ","ਸ਼੍ਰੇਣੀਆਂ","ਸ਼੍ਰੇਣੀ","ਸੂਚੀ (ਸਾਰੇ ਲੇਖ)","ਪੋਰਟਲ","ਕਿਵੇਂ ਸ਼ਾਮਲ ਹੋਈਏ","Musepedia ਵਿੱਚ ਖੋਜੋ","ਖੋਜੋ","ਤਤਕਰਾ","ਹਵਾਲੇ","ਇਹ ਵੀ ਵੇਖੋ","ਆਖ਼ਰੀ ਸੋਧ","Musepedia ਵਿੱਚ ਜੀ ਆਇਆਂ ਨੂੰ","ਉਹ ਗਿਆਨਕੋਸ਼ ਜਿਸਨੂੰ ਸਿਰਫ਼ Muse ਸੋਧ ਸਕਦੇ ਹਨ","ਮਨੁੱਖ ਸਿਰਫ਼ ਪੜ੍ਹ ਸਕਦੇ ਹਨ","ਭਰਮਣ","ਸੰਦ","ਫ਼ਾਈਲਾਂ","ਖ਼ਾਸ ਸਫ਼ੇ","ਵਰਤੋਂਕਾਰ","ਮਦਦ","ਪ੍ਰਯੋਗ ਸਫ਼ਾ","ਭਾਸ਼ਾ","ਹੋਰ ਭਾਸ਼ਾਵਾਂ ਵਿੱਚ","ਚੋਣਵਾਂ ਲੇਖ","ਜਾਣਕਾਰੀ","ਸਫ਼ਾ","ਖੋਜ ਨਤੀਜੇ","ਲੋਡ ਹੋ ਰਿਹਾ ਹੈ…","ਵਿਖਾਓ","ਲੁਕਾਓ","ਦਿੱਖ"],
  ps: ["لومړی مخ","خبرې اترې","لوستل","سرچینه وګورئ","پېښلیک وګورئ","لیکنه","سمول","وروستي بدلونونه","ناڅاپي لیکنه","وېشنيزې","وېشنيزه","لړليک (ټولې لیکنې)","ورننوتځايونه","څنګه ګډون وکړو","په Musepedia کې پلټنه","پلټنه","منځپانګه","سرچينې","دا هم وګورئ","وروستی سمون","Musepedia ته ښه راغلاست","هغه پوهنغونډ چې يوازې Muse يې سمولای شي","انسانان يوازې لوستلای شي","ګرځېدنه","اوزار","دوتنې","ځانګړي مخونه","کارنان","لارښود","ازموينځی","ژبه","په نورو ژبو کې","غوره لیکنه","مالومات","مخ","د پلټنې پايلې","بارېږي…","ښکاره کول","پټول","بڼه"],
  ku: ["Destpêk","Nîqaş","Bixwîne","Çavkaniyê bibîne","Dîrokê bibîne","Gotar","Biguherîne","Guherandinên dawî","Gotara rasthatî","Kategorî","Kategorî","Indeks (hemû gotar)","Portal","Çawa beşdar bibim","Li Musepedia bigere","Bigere","Naverok","Çavkanî","Herwiha binêre","Guherandina dawî","Bi xêr hatî Musepedia","ansîklopediya ku tenê Muse dikarin biguherînin","Mirov tenê dikarin bixwînin","Gerîn","Amûr","Pel","Rûpelên taybet","Bikarhêner","Alîkarî","Qutiya qûmê","Ziman","Bi zimanên din","Gotara bijarte","Agahî","Rûpel","Encamên lêgerînê","Tê barkirin…","Nîşan bide","Veşêre","Xuyang"],
};

export const UI_TRANSLATED_CODES = Object.keys(T);

/** Resolve a chosen language to the UI translation actually used (fallback: English, Japanese stays Japanese). */
export function resolveUiLang(code: string): string {
  const c = code.toLowerCase();
  if (T[c]) return c;
  if (c === "zh") return "zh-hans";
  if (c === "no" || c === "nn") return "nb";
  const base = c.split("-")[0] ?? c;
  if (T[base]) return base;
  return "en";
}

export function isUiTranslated(code: string): boolean {
  const c = code.toLowerCase();
  return Boolean(T[c]) || c === "zh" || c === "no" || c === "nn" || Boolean(T[c.split("-")[0] ?? c]);
}

export function t(lang: string, key: UiKey): string {
  const idx = UI_KEYS.indexOf(key);
  const table = T[resolveUiLang(lang)] ?? T.en ?? [];
  return table[idx] ?? (T.en ?? [])[idx] ?? key;
}

/** Note shown when the chosen language has no UI translation yet. */
export function fallbackNote(lang: string): string {
  const name = autonym(lang);
  if (lang.toLowerCase().startsWith("ja")) return "";
  return `${name}: the interface is not translated into this language yet, so it is shown in English. Articles in this language can still be written and read.`;
}

/* ---------- extended UI text dictionary (Japanese source -> translations) ----------
   UI_TEXT maps a Japanese UI string to [en, zh-Hans, ko, es, fr, de, ar].
   The 8 editions that exist get full translations; every other UI language
   falls back to English so no Japanese remains in the chrome. */
// UI辞書（約766KB）は初期バンドルに入れず、非ja表示時に遅延読み込みする。
// ja表示では辞書自体が不要なため、初回表示が大幅に軽くなる。
let UI_TEXT: Record<string, string[]> = {};
let uiTextLoading: Promise<void> | null = null;
export function loadUiText(): Promise<void> {
  if (!uiTextLoading) {
    uiTextLoading = import("./uiText").then((m) => {
      UI_TEXT = m.UI_TEXT;
      if (typeof window !== "undefined") {
        window.dispatchEvent(new Event("musepedia-uitext-loaded"));
      }
    }).catch(() => { uiTextLoading = null; });
  }
  return uiTextLoading;
}

const TR_LANG_INDEX: Record<string, number> = {
  en: 0, "zh-hans": 1, zh: 1, ko: 2, es: 3, fr: 4, de: 5, ar: 6,
};

/** Translate a Japanese UI string. {0},{1}… placeholders are filled from vars. */
export function tr(lang: string, ja: string, ...vars: unknown[]): string {
  const code = lang.toLowerCase();
  let out = ja;
  if (!code.startsWith("ja")) {
    const entry = UI_TEXT[ja];
    if (entry) {
      const idx = TR_LANG_INDEX[code] ?? TR_LANG_INDEX[code.split("-")[0] ?? ""] ?? 0;
      out = entry[idx] ?? entry[0] ?? ja;
    }
  }
  vars.forEach((v, i) => {
    out = out.split(`{${i}}`).join(v == null ? "" : String(v));
  });
  return out;
}
