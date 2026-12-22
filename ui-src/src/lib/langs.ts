// The languages phase understands when it is spoken to (phase 1). The recognizer is the browser's,
// so each one costs a line. The same list stands in crates/phase-engine/src/langs.rs.

/** setting, BCP-47 tag, its own name */
export const SPEECH: [string, string, string][] = [
  ['tr', 'tr-TR', 'Türkçe'],
  ['en', 'en-US', 'English'],
  ['en-GB', 'en-GB', 'English (UK)'],
  ['de', 'de-DE', 'Deutsch'],
  ['fr', 'fr-FR', 'Français'],
  ['es', 'es-ES', 'Español'],
  ['es-MX', 'es-MX', 'Español (Latinoamérica)'],
  ['it', 'it-IT', 'Italiano'],
  ['pt-BR', 'pt-BR', 'Português (Brasil)'],
  ['pt', 'pt-PT', 'Português'],
  ['nl', 'nl-NL', 'Nederlands'],
  ['pl', 'pl-PL', 'Polski'],
  ['ru', 'ru-RU', 'Русский'],
  ['uk', 'uk-UA', 'Українська'],
  ['ar', 'ar-SA', 'العربية'],
  ['az', 'az-AZ', 'Azərbaycanca'],
  ['fa', 'fa-IR', 'فارسی'],
  ['hi', 'hi-IN', 'हिन्दी'],
  ['ur', 'ur-PK', 'اردو'],
  ['bn', 'bn-BD', 'বাংলা'],
  ['id', 'id-ID', 'Bahasa Indonesia'],
  ['ms', 'ms-MY', 'Bahasa Melayu'],
  ['vi', 'vi-VN', 'Tiếng Việt'],
  ['th', 'th-TH', 'ไทย'],
  ['zh', 'zh-CN', '中文（简体）'],
  ['zh-TW', 'zh-TW', '中文（繁體）'],
  ['ja', 'ja-JP', '日本語'],
  ['ko', 'ko-KR', '한국어'],
  ['el', 'el-GR', 'Ελληνικά'],
  ['bg', 'bg-BG', 'Български'],
  ['ro', 'ro-RO', 'Română'],
  ['hu', 'hu-HU', 'Magyar'],
  ['cs', 'cs-CZ', 'Čeština'],
  ['sk', 'sk-SK', 'Slovenčina'],
  ['hr', 'hr-HR', 'Hrvatski'],
  ['sr', 'sr-RS', 'Српски'],
  ['sl', 'sl-SI', 'Slovenščina'],
  ['sq', 'sq-AL', 'Shqip'],
  ['sv', 'sv-SE', 'Svenska'],
  ['da', 'da-DK', 'Dansk'],
  ['nb', 'nb-NO', 'Norsk'],
  ['fi', 'fi-FI', 'Suomi'],
  ['he', 'he-IL', 'עברית'],
  ['ka', 'ka-GE', 'ქართული'],
  ['kk', 'kk-KZ', 'Қазақша'],
  ['uz', 'uz-UZ', 'Oʻzbekcha'],
  ['ta', 'ta-IN', 'தமிழ்'],
  ['sw', 'sw-KE', 'Kiswahili'],
];

/** 'de-AT', 'de' → the tag the recognizer gets; '' when it is none of these. */
export function tagOf(code: string): string {
  const c = code.toLowerCase();
  const exact = SPEECH.find(l => l[0].toLowerCase() === c || l[1].toLowerCase() === c);
  return (exact || SPEECH.find(l => l[0].toLowerCase() === c.split('-')[0]))?.[1] ?? '';
}
export const base = (tag: string): string => tag.toLowerCase().split('-')[0];

// Words phase itself must know at once in each language, without the agent:
// stop | yes | no | be quiet (it is reading aloud) | stop listening
const WORDS: Record<string, [string, string, string, string, string]> = {
  en: ['stop|cancel|never mind|enough|halt', 'yes|yeah|ok|okay|sure|allow', 'no|nope|deny|cancel', 'be quiet|quiet|hush|shut up|silence', 'stop listening|go to sleep|close yourself|goodbye'],
  de: ['stopp|halt|abbrechen|genug|hör auf', 'ja|okay|klar|erlauben|genau', 'nein|nicht|abbrechen', 'ruhe|sei still|leise', 'hör auf zuzuhören|geh schlafen|tschüss|schließ dich'],
  fr: ['stop|arrête|annule|ça suffit|assez', 'oui|ok|d\'accord|vas-y|autoriser', 'non|annule|refuser', 'tais-toi|silence|chut', 'arrête d\'écouter|au revoir|va dormir'],
  es: ['para|detente|cancela|basta|alto', 'sí|vale|de acuerdo|claro|permitir', 'no|cancela|rechazar', 'cállate|silencio', 'deja de escuchar|adiós|vete a dormir'],
  it: ['ferma|fermati|annulla|basta', 'sì|va bene|certo|consenti', 'no|annulla|rifiuta', 'silenzio|zitto|zitta', 'smetti di ascoltare|arrivederci|vai a dormire'],
  pt: ['para|pare|cancela|chega|basta', 'sim|ok|claro|pode|permitir', 'não|cancela|recusar', 'silêncio|cala a boca', 'para de ouvir|tchau|vai dormir'],
  nl: ['stop|annuleer|genoeg|hou op', 'ja|oké|prima|toestaan', 'nee|annuleer|weiger', 'stil|wees stil', 'stop met luisteren|tot ziens|ga slapen'],
  pl: ['stop|przestań|anuluj|wystarczy|dość', 'tak|dobrze|okej|zezwól', 'nie|anuluj|odrzuć', 'cicho|cisza', 'przestań słuchać|do widzenia|idź spać'],
  ru: ['стоп|остановись|отмена|хватит|стой', 'да|хорошо|ладно|разрешить', 'нет|отмена|запретить', 'тихо|замолчи|тишина', 'не слушай|хватит слушать|до свидания|иди спать'],
  uk: ['стоп|зупинись|скасуй|досить', 'так|добре|гаразд|дозволити', 'ні|скасуй|заборонити', 'тихо|замовкни', 'не слухай|до побачення|йди спати'],
  ar: ['توقف|قف|إلغاء|كفى', 'نعم|حسنا|موافق|أجل', 'لا|إلغاء|رفض', 'اسكت|هدوء', 'توقف عن الاستماع|مع السلامة'],
  az: ['dayan|dur|ləğv et|bəsdir', 'bəli|hə|oldu|icazə ver', 'xeyr|yox|ləğv et', 'sus|sakit', 'məni dinləmə|özünü bağla|sağ ol görüşərik'],
  fa: ['بایست|توقف|لغو|بس است|کافیه', 'بله|آره|باشه', 'نه|لغو', 'ساکت|خاموش', 'گوش نده|خداحافظ'],
  hi: ['रुको|रुक जाओ|बंद करो|बस|रद्द करो', 'हाँ|हां|ठीक है|जी', 'नहीं|रद्द करो', 'चुप|चुप रहो', 'सुनना बंद करो|अलविदा'],
  ur: ['رکو|رک جاؤ|بس|منسوخ', 'ہاں|جی|ٹھیک ہے', 'نہیں|منسوخ', 'چپ|خاموش', 'سننا بند کرو|خدا حافظ'],
  bn: ['থামো|বন্ধ করো|বাতিল', 'হ্যাঁ|ঠিক আছে', 'না|বাতিল', 'চুপ', 'শোনা বন্ধ করো|বিদায়'],
  id: ['berhenti|stop|batal|cukup', 'ya|oke|baik|izinkan', 'tidak|batal|tolak', 'diam|tenang', 'berhenti mendengarkan|sampai jumpa'],
  ms: ['berhenti|batal|cukup', 'ya|baik|okey|benarkan', 'tidak|batal|tolak', 'diam|senyap', 'berhenti mendengar|selamat tinggal'],
  vi: ['dừng|dừng lại|hủy|đủ rồi', 'có|vâng|được|đồng ý', 'không|hủy|từ chối', 'im lặng|im đi', 'đừng nghe nữa|tạm biệt'],
  th: ['หยุด|ยกเลิก|พอแล้ว', 'ใช่|ตกลง|โอเค', 'ไม่|ยกเลิก', 'เงียบ', 'หยุดฟัง|ลาก่อน'],
  zh: ['停|停下|停止|取消|够了|停止吧', '是|好|好的|可以|允许|允許', '不|不要|取消|拒绝|拒絕', '安静|安靜|闭嘴|閉嘴', '别听了|別聽了|停止听|再见|再見'],
  ja: ['止まって|止めて|ストップ|やめて|キャンセル|中止', 'はい|うん|いいよ|オーケー|許可', 'いいえ|いや|だめ|キャンセル', '静かに|黙って', '聞かないで|さようなら|おやすみ'],
  ko: ['멈춰|그만|정지|취소|스톱', '네|예|응|좋아|허용', '아니|아니요|취소|거부', '조용히|조용히 해', '듣지 마|안녕|잘 자'],
  el: ['σταμάτα|στοπ|ακύρωση|αρκετά', 'ναι|εντάξει|επιτρέπω', 'όχι|ακύρωση', 'ησυχία|σιωπή', 'σταμάτα να ακούς|αντίο'],
  bg: ['спри|стоп|отмени|достатъчно', 'да|добре|разреши', 'не|отмени', 'тихо|млъкни', 'спри да слушаш|довиждане'],
  ro: ['stop|oprește|anulează|ajunge|gata', 'da|bine|permite', 'nu|anulează|refuză', 'liniște|taci', 'nu mai asculta|la revedere'],
  hu: ['állj|stop|mégse|elég|hagyd abba', 'igen|oké|rendben|engedélyezem', 'nem|mégse', 'csend|csendben', 'ne hallgass|viszlát|aludj'],
  cs: ['stop|zastav|zruš|dost|stačí', 'ano|dobře|jo|povolit', 'ne|zruš|odmítnout', 'ticho|buď zticha', 'přestaň poslouchat|na shledanou'],
  sk: ['stop|zastav|zruš|dosť|stačí', 'áno|dobre|hej|povoliť', 'nie|zruš|odmietnuť', 'ticho|buď ticho', 'prestaň počúvať|dovidenia'],
  hr: ['stani|stop|otkaži|dosta', 'da|dobro|može|dopusti', 'ne|otkaži|odbij', 'tišina|tiho', 'prestani slušati|doviđenja'],
  sr: ['стани|стоп|откажи|доста|stani|dosta', 'да|добро|може|da|dobro|može', 'не|откажи|ne|otkaži', 'тихо|тишина|tiho', 'престани да слушаш|довиђења|doviđenja'],
  sl: ['ustavi|stop|prekliči|dovolj', 'ja|v redu|dobro|dovoli', 'ne|prekliči|zavrni', 'tiho|tišina', 'nehaj poslušati|nasvidenje'],
  sq: ['ndalo|stop|anulo|mjaft', 'po|mirë|dakord|lejo', 'jo|anulo|refuzo', 'qetësi|hesht', 'mos dëgjo|mirupafshim'],
  sv: ['stopp|sluta|avbryt|räcker', 'ja|okej|visst|tillåt', 'nej|avbryt|neka', 'tyst|var tyst', 'sluta lyssna|hej då'],
  da: ['stop|annuller|nok', 'ja|okay|fint|tillad', 'nej|annuller|afvis', 'stille|vær stille', 'stop med at lytte|farvel'],
  nb: ['stopp|avbryt|nok', 'ja|ok|greit|tillat', 'nei|avbryt|avslå', 'stille|vær stille', 'slutt å lytte|ha det'],
  fi: ['seis|lopeta|peruuta|riittää', 'kyllä|joo|okei|salli', 'ei|peruuta|estä', 'hiljaa|ole hiljaa', 'lopeta kuunteleminen|näkemiin'],
  he: ['עצור|די|בטל|מספיק', 'כן|בסדר|אוקיי|אשר', 'לא|בטל|דחה', 'שקט', 'תפסיק להקשיב|להתראות'],
  ka: ['გაჩერდი|შეჩერდი|გაუქმება|კმარა', 'კი|დიახ|კარგი', 'არა|გაუქმება', 'ჩუმად', 'ნუ მისმენ|ნახვამდის'],
  kk: ['тоқта|болды|бас тарту|жетеді', 'иә|жарайды|мақұл', 'жоқ|бас тарту', 'тыныш', 'тыңдама|сау бол'],
  uz: ['toʻxta|to‘xta|bekor qil|yetadi', 'ha|xoʻp|mayli|ruxsat', 'yoʻq|yo‘q|bekor qil', 'jim|jim boʻl', 'meni tinglama|xayr'],
  ta: ['நிறுத்து|ரத்து செய்|போதும்', 'ஆம்|சரி', 'இல்லை|ரத்து செய்', 'அமைதி', 'கேட்பதை நிறுத்து|போய் வருகிறேன்'],
  sw: ['simama|acha|ghairi|inatosha', 'ndiyo|sawa|ruhusu', 'hapana|ghairi|kataa', 'kimya|nyamaza', 'acha kusikiliza|kwaheri'],
};

export type Own = { stop: string[]; yes: string[]; no: string[]; hush: string[]; deaf: string[] };
export function ownWords(lang: string, norm: (t: string) => string): Own {
  const w = WORDS[lang] ?? ['', '', '', '', ''];
  const l = (i: number) => w[i].split('|').map(norm).filter(Boolean);
  return { stop: l(0), yes: l(1), no: l(2), hush: l(3), deaf: l(4) };
}
