//! What the till server says, in the cashier's language.
//!
//! The server answers in English. Its known answers get their Uzbek and
//! Russian text here. Anything else gets a plain sentence by its kind (no
//! permission, not found, changed meanwhile...) and the English original goes
//! to the log only, so no English reaches the screen.

use alpha_pos_api::ApiError;
use alpha_pos_core::Money;

use crate::i18n::{language, tr};

/// `e.say()` instead of `e.to_string()` wherever a till answer reaches the screen.
pub trait Say {
    fn say(&self) -> String;
}

impl Say for ApiError {
    fn say(&self) -> String {
        say(self)
    }
}

pub fn say(e: &ApiError) -> String {
    match e {
        ApiError::Network(_) => tr("Kassa serveri javob bermayapti", "Сервер кассы не отвечает", "The till server does not answer").to_string(),
        ApiError::Decode(_) => {
            tr("Kassa serveridan tushunarsiz javob keldi", "Непонятный ответ сервера кассы", "The till server gave an answer that makes no sense").to_string()
        }
        ApiError::LoggedOut(_) => session_ended(),
        ApiError::Licence { code, message } => licence(code, message),
        ApiError::Refused { status, message, code, .. } => refused(*status, message, code.as_deref()),
    }
}

fn session_ended() -> String {
    tr("Sessiya tugadi — qayta kiring", "Сессия завершена — войдите снова", "Session ended — please log in again").to_string()
}

fn licence(code: &str, message: &str) -> String {
    if language() == "en" {
        return message.to_string();
    }
    let c = format!("{code} {message}").to_lowercase();
    if c.contains("grace") || c.contains("offline") || c.contains("heartbeat") {
        tr(
            "Litsenziya serveri bilan uzoq vaqt aloqa boʻlmadi — internetni tekshiring yoki Alpha POS bilan bogʻlaning",
            "Долго нет связи с сервером лицензий — проверьте интернет или свяжитесь с Alpha POS",
            message,
        )
        .to_string()
    } else if c.contains("expired") {
        tr("Litsenziya muddati tugagan — Alpha POS bilan bogʻlaning", "Срок лицензии истёк — свяжитесь с Alpha POS", message).to_string()
    } else if c.contains("suspend") {
        tr("Litsenziya toʻxtatilgan — Alpha POS bilan bogʻlaning", "Лицензия приостановлена — свяжитесь с Alpha POS", message).to_string()
    } else {
        tr("Litsenziya faol emas — Alpha POS bilan bogʻlaning", "Лицензия не активна — свяжитесь с Alpha POS", message).to_string()
    }
}

fn refused(status: u16, message: &str, code: Option<&str>) -> String {
    let m = message.trim();
    // Already in a person's language (the server says a few things in Uzbek).
    if !m.is_ascii() || language() == "en" {
        return m.to_string();
    }
    if let Some(text) = by_code(code) {
        return text;
    }
    if let Some(text) = known(m) {
        return text;
    }
    log::info!("untranslated till answer (HTTP {status}): {m}");
    by_status(status)
}

fn by_code(code: Option<&str>) -> Option<String> {
    Some(
        match code? {
            "COMMAND_IN_PROGRESS" => {
                tr("Oldingi soʻrov hali bajarilmoqda — biroz kuting", "Предыдущий запрос ещё выполняется — подождите", "The first request is still in progress")
            }
            "INVALID_CODE" => tr("QR kod oʻqilmadi — qayta skanerlang", "QR-код не прочитан — отсканируйте ещё раз", "The QR code could not be read"),
            "SETTLEMENT_SYNC_INCOMPLETE" | "TENDER_ATTRIBUTION_INCOMPLETE" | "CANONICAL_SETTLEMENT_UNAVAILABLE" | "SETTLEMENT_CANONICAL_MISMATCH" => tr(
                "Smena hisob-kitobini saqlab boʻlmadi — qayta urinib koʻring yoki Alpha POS bilan bogʻlaning",
                "Не удалось сохранить итоги смены — попробуйте ещё раз или свяжитесь с Alpha POS",
                "The shift's settlement could not be saved",
            ),
            "terminal_close_required" => tr("Bu smenani oʻz kassasida yopish kerak", "Эту смену нужно закрыть на её кассе", "Close this shift on its own till"),
            _ => return None,
        }
        .to_string(),
    )
}

fn by_status(status: u16) -> String {
    match status {
        401 => session_ended(),
        403 => tr("Bunga ruxsatingiz yoʻq", "У вас нет на это прав", "You may not do this").to_string(),
        404 => tr("Topilmadi — roʻyxatni yangilang", "Не найдено — обновите список", "Not found").to_string(),
        409 => tr(
            "Maʼlumot oʻzgargan — yangilab, qayta urinib koʻring",
            "Данные изменились — обновите и попробуйте снова",
            "It changed meanwhile: refresh and try again",
        )
        .to_string(),
        429 => tr("Juda koʻp urinish — bir daqiqadan keyin qayta urinib koʻring", "Слишком много попыток — попробуйте через минуту", "Too many tries")
            .to_string(),
        500.. => tr("Kassa serverida xatolik — qayta urinib koʻring", "Ошибка на сервере кассы — попробуйте снова", "The till server failed").to_string(),
        _ => tr("Amalni bajarib boʻlmadi — maʼlumotlarni tekshiring", "Не удалось выполнить — проверьте данные", "It could not be done").to_string(),
    }
}

/// An amount the server wrote ("9000.00") as the till shows money ("9 000").
fn amount(text: &str) -> String {
    let figure: String = text.trim().chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
    Money::parse(&figure).map(Money::display).unwrap_or(figure)
}

fn known(m: &str) -> Option<String> {
    let low = m.to_lowercase();
    let low = low.trim_end_matches('.').trim();
    if let Some((_, uz, ru)) = EXACT.iter().find(|(en, _, _)| *en == low) {
        return Some(tr(uz, ru, m).to_string());
    }
    let say = |uz: &str, ru: &str| Some(tr(uz, ru, m).to_string());
    if let Some(rest) = low.strip_prefix("short by ") {
        let a = amount(rest);
        return say(&format!("Toʻlov yetmayapti: yana {a} kerak"), &format!("Не хватает оплаты: ещё {a}"));
    }
    if let Some(rest) = low.strip_prefix("this perk is limited to ") {
        let n: String = rest.chars().take_while(char::is_ascii_digit).collect();
        return say(&format!("Bu imtiyoz bir buyurtmaga {n} martagacha"), &format!("Эта привилегия — не больше {n} на заказ"));
    }
    if let Some(rest) = low.strip_prefix("this perk needs an order of at least ") {
        let a = amount(rest);
        return say(&format!("Bu imtiyoz uchun buyurtma kamida {a} boʻlishi kerak"), &format!("Для этой привилегии заказ должен быть от {a}"));
    }
    if low.starts_with("paid orders are missing their payment timestamp") {
        return say("Baʼzi toʻlangan buyurtmalarda toʻlov vaqti yozilmagan — Alpha POS bilan bogʻlaning", "У части оплаченных заказов нет времени оплаты — свяжитесь с Alpha POS");
    }
    if low.starts_with("tender attribution is incomplete") {
        return say("Baʼzi toʻlovlarning maʼlumoti toʻliq emas — Alpha POS bilan bogʻlaning", "Данные некоторых оплат неполные — свяжитесь с Alpha POS");
    }
    if low.contains("requires a count for every tender") || low.contains("missing tender counts") {
        return say("Har bir toʻlov turi uchun sanalgan summani kiriting", "Укажите пересчитанную сумму по каждому способу оплаты");
    }
    if low.starts_with("product with id ") {
        return say("Taom topilmadi — menyuni yangilang", "Блюдо не найдено — обновите меню");
    }
    if low.starts_with("you do not have permission to modify order") {
        return say("Bu buyurtmani oʻzgartirishga ruxsatingiz yoʻq", "У вас нет прав менять этот заказ");
    }
    if low.starts_with("you do not have permission to view order") {
        return say("Bu buyurtmani koʻrishga ruxsatingiz yoʻq", "У вас нет прав смотреть этот заказ");
    }
    if low.contains("stock") && (low.contains("insufficient") || low.contains("not enough") || low.contains("out of")) {
        return say("Omborda yetarli mahsulot yoʻq", "Недостаточно товара на складе");
    }
    if low.contains("shift") && (low.contains("another") || low.contains("device") || low.contains("terminal")) {
        return say("Smena boshqa kassada ochiq — avval oʻsha yerda yoping", "Смена открыта на другой кассе — сначала закройте её там");
    }
    None
}

/// The server's fixed answers (lower case, no final full stop): Uzbek, Russian.
const EXACT: &[(&str, &str, &str)] = &[
    // Orders
    ("order not found", "Buyurtma topilmadi", "Заказ не найден"),
    ("order item not found", "Bu taom buyurtmada topilmadi", "Позиция заказа не найдена"),
    ("product not found", "Taom topilmadi — menyuni yangilang", "Блюдо не найдено — обновите меню"),
    ("category not found", "Kategoriya topilmadi", "Категория не найдена"),
    ("order must have at least one item", "Buyurtmada kamida bitta taom boʻlishi kerak", "В заказе должно быть хотя бы одно блюдо"),
    ("cannot modify an order that has already been paid", "Toʻlangan buyurtmani oʻzgartirib boʻlmaydi", "Оплаченный заказ нельзя изменить"),
    ("cannot modify order that is not in preparing status", "Bu holatdagi buyurtmani oʻzgartirib boʻlmaydi", "Заказ в этом статусе нельзя изменить"),
    ("cannot modify cancelled order", "Bekor qilingan buyurtmani oʻzgartirib boʻlmaydi", "Отменённый заказ нельзя изменить"),
    ("cannot edit a cancelled order", "Bekor qilingan buyurtmani oʻzgartirib boʻlmaydi", "Отменённый заказ нельзя изменить"),
    ("a paid ticket cannot be reopened", "Toʻlangan buyurtmani qayta ochib boʻlmaydi", "Оплаченный заказ нельзя открыть снова"),
    ("invalid order type", "Buyurtma turi notoʻgʻri", "Неверный тип заказа"),
    ("invalid quantity", "Miqdor notoʻgʻri", "Неверное количество"),
    ("invalid status", "Buyurtmani bu holatga oʻtkazib boʻlmaydi", "Заказ нельзя перевести в этот статус"),
    ("illegal status transition", "Buyurtmani bu holatga oʻtkazib boʻlmaydi", "Заказ нельзя перевести в этот статус"),
    ("illegal order status transition", "Buyurtmani bu holatga oʻtkazib boʻlmaydi", "Заказ нельзя перевести в этот статус"),
    ("illegal change", "Bu oʻzgarishni qilib boʻlmaydi", "Это изменение невозможно"),
    ("order is already marked as ready", "Buyurtma allaqachon tayyor", "Заказ уже готов"),
    ("item is already marked as ready", "Bu taom allaqachon tayyor", "Это блюдо уже готово"),
    ("item is not marked as ready", "Bu taom hali tayyor emas", "Это блюдо ещё не готово"),
    ("order not assigned to you", "Bu buyurtma sizga biriktirilmagan", "Этот заказ не назначен вам"),
    ("operators create delivery orders only", "Operator faqat yetkazib berish buyurtmasini oladi", "Оператор принимает только доставку"),
    ("operators work with delivery orders only", "Operator faqat yetkazib berish buyurtmalari bilan ishlaydi", "Оператор работает только с доставкой"),
    ("valid uzbekistan phone required", "Oʻzbekiston telefon raqamini kiriting", "Введите номер телефона Узбекистана"),
    ("lat/lng out of range", "Xaritadagi nuqta notoʻgʻri", "Неверная точка на карте"),
    ("lat and lng required", "Xaritada nuqtani tanlang", "Выберите точку на карте"),
    ("order subtotal exceeds supported storage limits", "Buyurtma summasi juda katta", "Сумма заказа слишком большая"),
    ("only a manager can change the phone of a paid order", "Toʻlangan buyurtma telefonini faqat menejer oʻzgartira oladi", "Телефон оплаченного заказа меняет только менеджер"),
    ("this table already has an active ticket or is unavailable", "Bu stolda ochiq buyurtma bor", "За этим столом уже есть открытый заказ"),
    // Payment
    ("order already paid", "Buyurtma allaqachon toʻlangan", "Заказ уже оплачен"),
    ("cancelled order cannot be paid", "Bekor qilingan buyurtmani toʻlab boʻlmaydi", "Отменённый заказ нельзя оплатить"),
    ("payments do not cover the total", "Toʻlov summasi yetmayapti", "Оплаты не хватает"),
    ("non-cash overpayment is not allowed", "Kartadan ortiqcha toʻlab boʻlmaydi", "Безналичная переплата не допускается"),
    ("contradictory payment methods", "Toʻlov usullari bir-biriga zid", "Способы оплаты противоречат друг другу"),
    ("invalid amount", "Summa notoʻgʻri", "Неверная сумма"),
    ("insufficient funds", "Mablagʻ yetarli emas", "Недостаточно средств"),
    ("a manager must authorize paid-order refunds", "Toʻlangan buyurtmani qaytarishga menejer ruxsat berishi kerak", "Возврат оплаченного заказа подтверждает менеджер"),
    ("duplicate request - original is still in progress", "Oldingi soʻrov hali bajarilmoqda — biroz kuting", "Предыдущий запрос ещё выполняется — подождите"),
    // Shift and staff
    ("an active cashier shift is required to settle money", "Avval smenani oching", "Сначала откройте смену"),
    ("cashier has no active shift", "Avval smenani oching", "Сначала откройте смену"),
    ("cashier not found or inactive", "Kassir topilmadi yoki bloklangan", "Кассир не найден или заблокирован"),
    ("invalid cashier", "Kassir topilmadi yoki bloklangan", "Кассир не найден или заблокирован"),
    ("shift not found", "Smena topilmadi", "Смена не найдена"),
    ("shift is not active", "Ochiq smena yoʻq", "Нет открытой смены"),
    ("no active shift to end", "Ochiq smena yoʻq", "Нет открытой смены"),
    ("shift must be ended before reconciling", "Avval smenani yoping", "Сначала закройте смену"),
    ("user already has an active shift", "Bu xodimning smenasi allaqachon ochiq", "У сотрудника уже открыта смена"),
    ("only pos staff can start a shift", "Smenani faqat kassa xodimi ochadi", "Смену открывает только сотрудник кассы"),
    ("suspended user cannot start a shift", "Bu xodim bloklangan — menejerga murojaat qiling", "Этот сотрудник заблокирован — обратитесь к менеджеру"),
    ("account is suspended", "Bu xodim bloklangan — menejerga murojaat qiling", "Этот сотрудник заблокирован — обратитесь к менеджеру"),
    ("invalid actual cash", "Kassadagi naqd summa notoʻgʻri", "Неверная сумма наличных в кассе"),
    ("cannot reconcile an invalid drawer balance", "Kassa qoldigʻi notoʻgʻri", "Неверный остаток кассы"),
    ("user not found", "Xodim topilmadi", "Сотрудник не найден"),
    ("invalid credentials", "PIN notoʻgʻri", "Неверный PIN"),
    ("too many login attempts. please wait and try again", "Juda koʻp urinish — biroz kuting", "Слишком много попыток — подождите"),
    ("admin accounts cannot log in here", "Administrator kassaga kira olmaydi", "Администратор не входит в кассу"),
    ("invalid secret word", "Maxfiy soʻz notoʻgʻri", "Неверное секретное слово"),
    // Sessions and rights
    ("invalid session", "Sessiya tugadi — qayta kiring", "Сессия завершена — войдите снова"),
    ("session not provided", "Sessiya tugadi — qayta kiring", "Сессия завершена — войдите снова"),
    ("session not found", "Sessiya tugadi — qayta kiring", "Сессия завершена — войдите снова"),
    ("session revoked", "Sessiya tugadi — qayta kiring", "Сессия завершена — войдите снова"),
    ("authentication required", "Sessiya tugadi — qayta kiring", "Сессия завершена — войдите снова"),
    ("unauthorized", "Sessiya tugadi — qayta kiring", "Сессия завершена — войдите снова"),
    ("forbidden", "Bunga ruxsatingiz yoʻq", "У вас нет на это прав"),
    ("you do not have permission to perform this action", "Bunga ruxsatingiz yoʻq", "У вас нет на это прав"),
    ("you are not authorized for this branch", "Bu filialga ruxsatingiz yoʻq", "У вас нет доступа к этому филиалу"),
    // Discounts
    ("discount not found", "Chegirma topilmadi", "Скидка не найдена"),
    ("discount code not found", "Chegirma kodi topilmadi", "Код скидки не найден"),
    ("order discount not found", "Chegirma topilmadi", "Скидка не найдена"),
    ("discount type not found", "Chegirma turi topilmadi", "Тип скидки не найден"),
    ("invalid discount method", "Chegirma usuli notoʻgʻri", "Неверный способ скидки"),
    ("this discount has expired", "Bu chegirma muddati tugagan", "Срок этой скидки истёк"),
    ("this discount is not active", "Bu chegirma faol emas", "Эта скидка не активна"),
    ("this discount is not yet available", "Bu chegirma hali boshlanmagan", "Эта скидка ещё не началась"),
    ("this discount has reached its usage limit", "Bu chegirma limiti tugagan", "Лимит этой скидки исчерпан"),
    ("you have reached the usage limit for this discount", "Bu chegirma limiti tugagan", "Лимит этой скидки исчерпан"),
    ("this discount is available to staff customers only", "Bu chegirma faqat xodimlar uchun", "Эта скидка только для сотрудников"),
    ("this discount is already applied to the order", "Bu chegirma buyurtmaga allaqachon qoʻllangan", "Эта скидка уже применена"),
    ("discount does not apply to this order", "Bu chegirma bu buyurtmaga tegishli emas", "Эта скидка не подходит к заказу"),
    ("cannot apply discount to a paid order", "Toʻlangan buyurtmaga chegirma qoʻllab boʻlmaydi", "К оплаченному заказу скидку не применить"),
    ("cannot apply discount to a cancelled order", "Bekor qilingan buyurtmaga chegirma qoʻllab boʻlmaydi", "К отменённому заказу скидку не применить"),
    ("you can only change discounts on your own orders", "Chegirmani faqat oʻz buyurtmangizda oʻzgartira olasiz", "Скидку можно менять только в своём заказе"),
    // Couriers
    ("courier not found", "Kuryer topilmadi", "Курьер не найден"),
    ("delivery person not found", "Kuryer topilmadi", "Курьер не найден"),
    ("cannot assign a courier to a cancelled order", "Bekor qilingan buyurtmaga kuryer biriktirib boʻlmaydi", "Отменённому заказу нельзя назначить курьера"),
    ("a courier with this phone already exists", "Bu telefon raqamli kuryer bor", "Курьер с этим номером уже есть"),
    // Smart Coin
    ("gift already on this order", "Bu sovgʻa buyurtmada bor", "Этот подарок уже в заказе"),
    ("gifts can be added to preparing or ready orders only", "Sovgʻani faqat tayyorlanayotgan yoki tayyor buyurtmaga qoʻshish mumkin", "Подарок добавляется только к готовящемуся или готовому заказу"),
    ("perks can be added to preparing or ready orders only", "Imtiyozni faqat tayyorlanayotgan yoki tayyor buyurtmaga qoʻshish mumkin", "Привилегия добавляется только к готовящемуся или готовому заказу"),
    ("the gift product is not on this till yet; sync and try again", "Sovgʻa taomi kassada hali yoʻq — biroz kutib qayta urinib koʻring", "Подарка ещё нет на кассе — попробуйте чуть позже"),
    ("a gift product must cost 0", "Sovgʻa taomi bepul boʻlishi kerak", "Подарочное блюдо должно быть бесплатным"),
    ("a perk price must be between 0 and the list price", "Imtiyoz narxi notoʻgʻri", "Неверная цена привилегии"),
    ("a smart coin gift or perk line is one unit; add or remove it instead", "Smart Coin sovgʻasi bitta dona: qoʻshing yoki olib tashlang", "Подарок Smart Coin — одна штука: добавьте или уберите"),
    ("remove the smart coin perk lines before changing the phone", "Telefonni oʻzgartirishdan oldin Smart Coin imtiyozlarini olib tashlang", "Перед сменой телефона уберите привилегии Smart Coin"),
    ("client not found", "Mijoz topilmadi", "Клиент не найден"),
    ("cannot reach cloud server", "Bulut serveriga ulanib boʻlmadi", "Нет связи с облачным сервером"),
    ("sync not enabled", "Bulut bilan sinxronlash yoqilmagan", "Синхронизация с облаком выключена"),
    // Printing
    ("print claim not found", "Chek navbati oʻzgardi — qayta urinib koʻring", "Очередь печати изменилась — попробуйте ещё раз"),
    ("print claim is no longer owned", "Chek navbati oʻzgardi — qayta urinib koʻring", "Очередь печати изменилась — попробуйте ещё раз"),
    // Generic
    ("not found", "Topilmadi", "Не найдено"),
    ("validation failed", "Maʼlumotlar notoʻgʻri", "Неверные данные"),
    ("bad request", "Maʼlumotlar notoʻgʻri", "Неверные данные"),
    ("name is required", "Ismni kiriting", "Введите имя"),
    ("code is required", "Kodni kiriting", "Введите код"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(status: u16, message: &str) -> ApiError {
        ApiError::Refused { status, message: message.into(), code: None, errors: None, details: None }
    }

    #[test]
    fn every_server_answer_has_turkish() {
        let missing: Vec<_> = EXACT.iter().filter(|(_, uz, _)| crate::i18n::turkish(uz, "\0").is_none()).map(|(en, _, _)| *en).collect();
        assert!(missing.is_empty(), "add their Uzbek to BY_UZ in crates/app/src/i18n_tr.rs: {missing:?}");
    }

    #[test]
    fn no_english_reaches_the_cashier() {
        crate::i18n::set_language("uz");
        assert_eq!(say(&refused(400, "Order already paid")), "Buyurtma allaqachon toʻlangan");
        // Money is written as on screen: a non-breaking space between thousands.
        assert_eq!(say(&refused(422, "Short by 9000.00")), "Toʻlov yetmayapti: yana 9\u{a0}000 kerak");
        assert_eq!(say(&refused(403, "You do not have permission to modify order #12 (operators work with online orders and deliveries).")), "Bu buyurtmani oʻzgartirishga ruxsatingiz yoʻq");
        assert_eq!(say(&refused(409, "Something brand new")), "Maʼlumot oʻzgargan — yangilab, qayta urinib koʻring");
        // Already Uzbek (it has an Uzbek letter): shown as the server wrote it.
        assert_eq!(say(&refused(400, "Buyurtma toʻlangan")), "Buyurtma toʻlangan");
        crate::i18n::set_language("ru");
        assert_eq!(say(&refused(400, "Order already paid.")), "Заказ уже оплачен");
        crate::i18n::set_language("uz");
    }

    #[test]
    fn a_shift_close_refusal_says_what_to_do() {
        crate::i18n::set_language("uz");
        let missing = "Paid orders are missing their payment timestamp (order ids: 12, 15); repair or re-sync their payment headers before closing the shift";
        assert!(say(&refused(400, missing)).contains("toʻlov vaqti"));
        let tender = "Tender attribution is incomplete (order ids: 7); repair or re-sync the payment/refund evidence before closing the shift";
        assert!(say(&refused(400, tender)).contains("toʻliq emas"));
        assert!(say(&refused(400, "Manager-assisted shift close is missing tender counts for: CARD, UZCARD.")).contains("sanalgan summa"));
        let settlement = ApiError::Refused { status: 400, message: "Settlement sync incomplete".into(), code: Some("SETTLEMENT_SYNC_INCOMPLETE".into()), errors: None, details: None };
        assert!(say(&settlement).starts_with("Smena hisob-kitobini"));
    }
}
