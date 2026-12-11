//! The feedback box's words in the 14 languages (same wording as the other
//! Highbough Windows apps). The language follows Windows' display language;
//! the rest of Browser Picker is English.

use crate::feedback::Texts;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    De,
    Fr,
    Es,
    It,
    Pt,
    Nl,
    Pl,
    Tr,
    Ru,
    Ja,
    Ko,
    ZhHans,
    ZhHant,
}

impl Lang {
    /// Maps `de`, `pt-BR`, `zh-Hant-TW` and the like; unknown gets English.
    pub fn from_locale(locale: &str) -> Lang {
        let lower = locale.to_ascii_lowercase();
        let mut parts = lower.split(['-', '_']);
        let language = parts.next().unwrap_or("");
        let rest: Vec<&str> = parts.collect();
        match language {
            "de" => Lang::De,
            "fr" => Lang::Fr,
            "es" => Lang::Es,
            "it" => Lang::It,
            "pt" => Lang::Pt,
            "nl" => Lang::Nl,
            "pl" => Lang::Pl,
            "tr" => Lang::Tr,
            "ru" => Lang::Ru,
            "ja" => Lang::Ja,
            "ko" => Lang::Ko,
            "zh" if rest.iter().any(|p| ["hant", "tw", "hk", "mo"].contains(p)) => Lang::ZhHant,
            "zh" => Lang::ZhHans,
            _ => Lang::En,
        }
    }

    /// The language Windows is displayed in.
    pub fn system() -> Lang {
        Lang::from_locale(&crate::rate::system_locale())
    }
}

impl Lang {
    /// The "What would make this better?" box in this language.
    pub fn feedback_texts(self) -> Texts {
        match self {
            Lang::En => Texts::ENGLISH,
            Lang::De => Texts {
                link: "Was würde die App besser machen?",
                title: "Was würde die App besser machen?",
                intro: "Fehlt etwas, ist etwas unklar oder störend? Sagen Sie es dem Entwickler. Gesendet werden nur Ihre Nachricht und die App-Version, nie Ihr Name oder Ihre E-Mail-Adresse.",
                hint: "Besser wäre es, wenn ...",
                send: "Senden",
                sending: "Wird gesendet ...",
                cancel: "Abbrechen",
                close: "Schließen",
                thanks: "Vielen Dank. Jede Nachricht wird gelesen.",
                failed: "Senden fehlgeschlagen. Prüfen Sie Ihre Verbindung und versuchen Sie es erneut.",
            },
            Lang::Fr => Texts {
                link: "Qu'est-ce qui rendrait l'application meilleure ?",
                title: "Qu'est-ce qui rendrait l'application meilleure ?",
                intro: "Quelque chose manque, est déroutant ou agaçant ? Dites-le au développeur. Seuls votre message et la version de l'application sont envoyés, jamais votre nom ni votre adresse e-mail.",
                hint: "Ce serait mieux si...",
                send: "Envoyer",
                sending: "Envoi...",
                cancel: "Annuler",
                close: "Fermer",
                thanks: "Merci. Chaque message est lu.",
                failed: "Échec de l'envoi. Vérifiez votre connexion et réessayez.",
            },
            Lang::Es => Texts {
                link: "¿Qué haría mejor esta aplicación?",
                title: "¿Qué haría mejor esta aplicación?",
                intro: "¿Falta algo, hay algo confuso o molesto? Cuénteselo al desarrollador. Solo se envían su mensaje y la versión de la aplicación, nunca su nombre ni su correo electrónico.",
                hint: "Sería mejor si...",
                send: "Enviar",
                sending: "Enviando...",
                cancel: "Cancelar",
                close: "Cerrar",
                thanks: "Gracias. Se leen todos los mensajes.",
                failed: "No se pudo enviar. Compruebe su conexión e inténtelo de nuevo.",
            },
            Lang::It => Texts {
                link: "Cosa renderebbe l'app migliore?",
                title: "Cosa renderebbe l'app migliore?",
                intro: "Manca qualcosa, c'è qualcosa di poco chiaro o fastidioso? Lo dica allo sviluppatore. Vengono inviati solo il messaggio e la versione dell'app, mai il nome o l'indirizzo email.",
                hint: "Sarebbe meglio se...",
                send: "Invia",
                sending: "Invio in corso...",
                cancel: "Annulla",
                close: "Chiudi",
                thanks: "Grazie. Ogni messaggio viene letto.",
                failed: "Invio non riuscito. Controlli la connessione e riprovi.",
            },
            Lang::Pt => Texts {
                link: "O que tornaria o aplicativo melhor?",
                title: "O que tornaria o aplicativo melhor?",
                intro: "Falta algo, algo está confuso ou incomoda? Conte ao desenvolvedor. Só são enviadas a sua mensagem e a versão do aplicativo, nunca o seu nome ou e-mail.",
                hint: "Seria melhor se...",
                send: "Enviar",
                sending: "Enviando...",
                cancel: "Cancelar",
                close: "Fechar",
                thanks: "Obrigado. Todas as mensagens são lidas.",
                failed: "Não foi possível enviar. Verifique a sua conexão e tente novamente.",
            },
            Lang::Nl => Texts {
                link: "Wat zou de app beter maken?",
                title: "Wat zou de app beter maken?",
                intro: "Mist er iets, is iets onduidelijk of irritant? Laat het de ontwikkelaar weten. Alleen uw bericht en de appversie worden verzonden, nooit uw naam of e-mailadres.",
                hint: "Het zou beter zijn als...",
                send: "Verzenden",
                sending: "Bezig met verzenden...",
                cancel: "Annuleren",
                close: "Sluiten",
                thanks: "Bedankt. Elk bericht wordt gelezen.",
                failed: "Verzenden mislukt. Controleer uw verbinding en probeer het opnieuw.",
            },
            Lang::Pl => Texts {
                link: "Co ulepszyłoby tę aplikację?",
                title: "Co ulepszyłoby tę aplikację?",
                intro: "Czegoś brakuje, coś jest niejasne lub irytujące? Napisz o tym twórcy aplikacji. Wysyłana jest tylko wiadomość i wersja aplikacji, nigdy imię, nazwisko ani adres e-mail.",
                hint: "Byłoby lepiej, gdyby...",
                send: "Wyślij",
                sending: "Wysyłanie...",
                cancel: "Anuluj",
                close: "Zamknij",
                thanks: "Dziękujemy. Czytamy każdą wiadomość.",
                failed: "Nie udało się wysłać. Sprawdź połączenie i spróbuj ponownie.",
            },
            Lang::Tr => Texts {
                link: "Bu uygulamayı ne daha iyi yapar?",
                title: "Bu uygulamayı ne daha iyi yapar?",
                intro: "Eksik, kafa karıştırıcı ya da can sıkıcı bir şey mi var? Geliştiriciye yazın. Yalnızca notunuz ve uygulama sürümü gönderilir; adınız veya e-posta adresiniz asla gönderilmez.",
                hint: "Şöyle olsa daha iyi olurdu...",
                send: "Gönder",
                sending: "Gönderiliyor...",
                cancel: "İptal",
                close: "Kapat",
                thanks: "Teşekkürler. Her not okunur.",
                failed: "Gönderilemedi. Bağlantınızı kontrol edip yeniden deneyin.",
            },
            Lang::Ru => Texts {
                link: "Что сделало бы приложение лучше?",
                title: "Что сделало бы приложение лучше?",
                intro: "Чего-то не хватает, что-то непонятно или раздражает? Напишите разработчику. Отправляются только ваше сообщение и версия приложения, но никогда ваше имя или адрес электронной почты.",
                hint: "Было бы лучше, если бы...",
                send: "Отправить",
                sending: "Отправка...",
                cancel: "Отмена",
                close: "Закрыть",
                thanks: "Спасибо. Мы читаем каждое сообщение.",
                failed: "Не удалось отправить. Проверьте подключение и попробуйте ещё раз.",
            },
            Lang::Ja => Texts {
                link: "このアプリをもっと良くするには？",
                title: "このアプリをもっと良くするには？",
                intro: "足りない機能、わかりにくい点、気になる点はありませんか？開発者にお知らせください。送信されるのはメッセージとアプリのバージョンだけで、名前やメールアドレスは送信されません。",
                hint: "こうなるともっと良い…",
                send: "送信",
                sending: "送信中…",
                cancel: "キャンセル",
                close: "閉じる",
                thanks: "ありがとうございます。すべてのメッセージに目を通しています。",
                failed: "送信できませんでした。接続を確認して、もう一度お試しください。",
            },
            Lang::Ko => Texts {
                link: "이 앱을 더 좋게 만들려면?",
                title: "이 앱을 더 좋게 만들려면?",
                intro: "부족한 점, 헷갈리는 점, 불편한 점이 있나요? 개발자에게 알려 주세요. 메시지와 앱 버전만 전송되며, 이름이나 이메일 주소는 전송되지 않습니다.",
                hint: "이렇게 되면 더 좋겠어요...",
                send: "보내기",
                sending: "보내는 중...",
                cancel: "취소",
                close: "닫기",
                thanks: "감사합니다. 모든 메시지를 읽고 있습니다.",
                failed: "보내지 못했습니다. 연결을 확인하고 다시 시도해 주세요.",
            },
            Lang::ZhHans => Texts {
                link: "怎样能让这个应用更好？",
                title: "怎样能让这个应用更好？",
                intro: "有缺少的功能、令人困惑或烦人的地方吗？请告诉开发者。只会发送您的留言和应用版本，绝不会发送您的姓名或电子邮件地址。",
                hint: "如果……会更好",
                send: "发送",
                sending: "正在发送…",
                cancel: "取消",
                close: "关闭",
                thanks: "谢谢。每条留言都会被阅读。",
                failed: "发送失败。请检查网络连接后重试。",
            },
            Lang::ZhHant => Texts {
                link: "怎樣能讓這個應用程式更好？",
                title: "怎樣能讓這個應用程式更好？",
                intro: "有缺少的功能、令人困惑或惱人的地方嗎？請告訴開發者。只會傳送您的留言和應用程式版本，絕不會傳送您的姓名或電子郵件地址。",
                hint: "如果……會更好",
                send: "傳送",
                sending: "正在傳送…",
                cancel: "取消",
                close: "關閉",
                thanks: "謝謝。每則留言都會被閱讀。",
                failed: "傳送失敗。請檢查網路連線後再試一次。",
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_its_own_feedback_words() {
        let mut seen = std::collections::HashSet::new();
        for l in [Lang::En, Lang::De, Lang::Fr, Lang::Es, Lang::It, Lang::Pt, Lang::Nl,
                  Lang::Pl, Lang::Tr, Lang::Ru, Lang::Ja, Lang::Ko, Lang::ZhHans, Lang::ZhHant] {
            let t = l.feedback_texts();
            assert!(!t.link.is_empty() && !t.send.is_empty() && !t.failed.is_empty());
            seen.insert(t.intro);
        }
        assert_eq!(seen.len(), 14);
    }

    #[test]
    fn locales_map() {
        assert_eq!(Lang::from_locale("zh-TW"), Lang::ZhHant);
        assert_eq!(Lang::from_locale("zh-CN"), Lang::ZhHans);
        assert_eq!(Lang::from_locale("pt-BR"), Lang::Pt);
        assert_eq!(Lang::from_locale("sv-SE"), Lang::En);
    }
}
