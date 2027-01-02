//! What the postcards say, apart from the Dock's own texts: one file per
//! language, each with every scene and every mascot (or it does not compile).

use muelle_config::{Language, MascotCharacter};

use super::Scene;

mod ar;
mod bn;
mod de;
mod en;
mod es;
mod fa;
mod fr;
mod hi;
mod id;
mod it;
mod ja;
mod ko;
mod pt;
mod ru;
mod tr;
mod vi;
mod zh;
mod zh_tw;

pub struct Texts {
    /// The place and the message of each scene, in `Scene`'s order.
    pub scenes: [(&'static str, &'static str); Scene::ALL.len()],
    /// Two closing notes for each mascot, in the order of `character`.
    pub notes: [[&'static str; 2]; 7],
}

pub fn text() -> &'static Texts {
    of(crate::strings::language())
}

/// The album's name.
pub fn album() -> &'static str {
    match crate::strings::language() {
        Language::Ar => "البطاقات البريدية",
        Language::Bn => "পোস্টকার্ড",
        Language::De => "Postkarten",
        Language::Es => "Postales",
        Language::Fa => "کارت‌پستال‌ها",
        Language::Fr => "Cartes postales",
        Language::Hi => "पोस्टकार्ड",
        Language::Ja => "ポストカード",
        Language::It => "Cartoline",
        Language::Ko => "엽서",
        Language::Pt => "Cartões-postais",
        Language::Ru => "Открытки",
        Language::Tr => "Kartpostallar",
        Language::Zh | Language::ZhTw => "明信片",
        Language::Vi => "Bưu thiếp",
        Language::Id => "Kartu pos",
        Language::En | Language::Auto => "Postcards",
    }
}

/// The secret golden postcard unlocked once all regular and rare postcards are
/// collected: `(title, message, note)`.
pub fn finale() -> (&'static str, &'static str, &'static str) {
    finale_of(crate::strings::language())
}

fn finale_of(language: Language) -> (&'static str, &'static str, &'static str) {
    match language {
        Language::Es => (
            "Tu propio escritorio",
            "Fui a Marte, la Atlántida y un deploy en viernes. El mejor sitio es aquí.",
            "P. D.: Viáticos: $0. Pago aceptado: una palmadita en el Dock.",
        ),
        Language::Fr => (
            "Ton propre bureau",
            "Mars, l'Atlantide, un déploiement le vendredi… le mieux reste ici.",
            "P.-S. Frais de voyage : 0 €. Paiement : une tape sur le Dock.",
        ),
        Language::De => (
            "Dein eigener Desktop",
            "Mars, Atlantis, Freitags-Deploy… am schönsten ist es hier im Dock.",
            "P. S. Reisekosten: 0 €. Bezahlung: einmal kurz aufs Dock klopfen.",
        ),
        Language::Pt => (
            "A tua própria área",
            "Fui a Marte, Atlântida e um deploy na sexta. O melhor lugar é aqui.",
            "P. S. Despesas: $0. Pagamento aceito: um carinho no Dock.",
        ),
        Language::Ru => (
            "Твой рабочий стол",
            "Марс, Атлантида, деплой в пятницу… а лучше всего всё равно здесь.",
            "P. S. Командировочные: 0 ₽. Оплата: погладь меня в доке.",
        ),
        Language::Zh => (
            "你自己的桌面",
            "去过火星、亚特兰蒂斯和周五上线……最好的地方还是这里。",
            "附：差旅费 ¥0，报酬只要在程序坞上摸摸我就好。",
        ),
        Language::ZhTw => (
            "你自己的桌面",
            "去過火星、亞特蘭提斯和週五部署……最棒的地方還是這裡。",
            "附：差旅費 $0，報酬只要在 Dock 上摸摸我就好。",
        ),
        Language::Ja => (
            "あなたのデスクトップ",
            "火星もアトランティスも金曜デプロイも旅したけど、一番はここ。",
            "追伸：旅費は0円。お礼にDockでなでてね。",
        ),
        Language::Ko => (
            "바로 이 바탕 화면",
            "화성, 아틀란티스, 금요일 배포까지 다녀왔지만 제일 좋은 곳은 여기야.",
            "추신: 출장비 0원. 결제는 Dock에서 한 번 쓰다듬기로.",
        ),
        Language::It => (
            "Il tuo desktop",
            "Marte, Atlantide e un deploy di venerdì… il posto migliore resta qui.",
            "P.S. Rimborso spese: 0 €. Accetto una carezza sul Dock.",
        ),
        Language::Tr => (
            "Kendi masaüstün",
            "Mars, Atlantis ve cuma dağıtımı gördüm… en güzel yer hâlâ burası.",
            "Not: Yol masrafı 0 ₺. Ödeme: Dock'ta ufak bir okşama.",
        ),
        Language::Vi => (
            "Màn hình của bạn",
            "Đi Sao Hỏa, Atlantis và cả deploy thứ Sáu… tuyệt nhất vẫn là ở đây.",
            "T.B. Công tác phí: 0đ. Thanh toán bằng một cái xoa đầu trên Dock.",
        ),
        Language::Id => (
            "Desktop milikmu",
            "Ke Mars, Atlantis, sampai deploy hari Jumat… terbaik tetap di sini.",
            "NB: Biaya jalan Rp0. Cukup elus aku sekali di Dock.",
        ),
        Language::Ar => (
            "سطح مكتبك",
            "زرت المريخ وأتلانتس ونشر الجمعة، وأجمل مكان ما زال هنا.",
            "ملاحظة: مصاريف السفر 0$. يكفيني ربتة لطيفة على الـ Dock.",
        ),
        Language::Fa => (
            "میز کار خودت",
            "مریخ، آتلانتیس و دیپلوی جمعه را دیدم؛ بهترین جا هنوز همین‌جاست.",
            "پ.ن: هزینه سفر صفر. دستمزد: یک نوازش روی داک.",
        ),
        Language::Hi => (
            "तुम्हारा डेस्कटॉप",
            "मंगल, अटलांटिस और शुक्रवार का डिप्लॉय देखा, सबसे अच्छी जगह यहीं है।",
            "पुनश्च: यात्रा खर्च ₹0। भुगतान: Dock पर एक प्यार भरी थपकी।",
        ),
        Language::Bn => (
            "তোমার নিজের ডেস্কটপ",
            "মঙ্গল, আটলান্টিস আর শুক্রবারের ডিপ্লয় ঘুরলাম, সেরা জায়গা এটাই।",
            "পুনশ্চ: ভ্রমণ খরচ ০ টাকা। ডকে একটু আদরই যথেষ্ট।",
        ),
        Language::En | Language::Auto => (
            "Your own desktop",
            "Mars, Atlantis, and a Friday deploy. The best spot is still right here.",
            "P.S. Travel expenses: $0. Payment accepted: one pat on the Dock.",
        ),
    }
}

fn of(language: Language) -> &'static Texts {
    match language {
        Language::Ar => &ar::TEXT,
        Language::Bn => &bn::TEXT,
        Language::De => &de::TEXT,
        Language::Es => &es::TEXT,
        Language::Fa => &fa::TEXT,
        Language::Fr => &fr::TEXT,
        Language::Hi => &hi::TEXT,
        Language::Ja => &ja::TEXT,
        Language::It => &it::TEXT,
        Language::Ko => &ko::TEXT,
        Language::Pt => &pt::TEXT,
        Language::Ru => &ru::TEXT,
        Language::Tr => &tr::TEXT,
        Language::Zh => &zh::TEXT,
        Language::ZhTw => &zh_tw::TEXT,
        Language::Vi => &vi::TEXT,
        Language::Id => &id::TEXT,
        Language::En | Language::Auto => &en::TEXT,
    }
}

pub fn character(character: MascotCharacter) -> usize {
    match character {
        MascotCharacter::Crab => 0,
        MascotCharacter::Cat => 1,
        MascotCharacter::Fox => 2,
        MascotCharacter::Capybara => 3,
        MascotCharacter::Mochi => 4,
        // The girl's notes suit anyone.
        MascotCharacter::Girl | MascotCharacter::Custom => 5,
        MascotCharacter::Santa => 6,
    }
}

#[cfg(test)]
pub const LANGUAGES: [Language; 18] = [
    Language::En,
    Language::Ar,
    Language::Bn,
    Language::De,
    Language::Es,
    Language::Fa,
    Language::Fr,
    Language::Hi,
    Language::Ja,
    Language::It,
    Language::Ko,
    Language::Pt,
    Language::Ru,
    Language::Tr,
    Language::Zh,
    Language::ZhTw,
    Language::Vi,
    Language::Id,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_says_everything_and_short_enough_for_the_card() {
        for language in LANGUAGES {
            let texts = of(language);
            for (place, message) in texts.scenes {
                assert!((1..=30).contains(&place.chars().count()), "{place}");
                assert!((4..=75).contains(&message.chars().count()), "{message}");
            }
            for note in texts.notes.iter().flatten() {
                assert!((4..=65).contains(&note.chars().count()), "{note}");
            }
            let (place, message, note) = finale_of(language);
            assert!(
                (1..=30).contains(&place.chars().count()),
                "{language:?}: {place}"
            );
            assert!(
                (4..=75).contains(&message.chars().count()),
                "{language:?}: {message}"
            );
            assert!(
                (4..=65).contains(&note.chars().count()),
                "{language:?}: {note}"
            );
        }
    }
}
