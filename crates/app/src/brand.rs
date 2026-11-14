//! Which cafe this build is for. One installer per cafe, named at build time:
//!
//!   ALPHA_POS_BRAND="Shehir Cafe" ALPHA_POS_UPDATE_URL="" ALPHA_POS_SMART_COIN=off tools/build-installer.sh
//!
//! - `ALPHA_POS_BRAND`: the cafe's name on a fresh install (the top bar, the
//!   sign-in screen, the receipt title, the customer display). A manager can
//!   still change it in Settings → Receipt.
//! - `ALPHA_POS_UPDATE_URL`: that cafe's update manifest; empty = no updates.
//!   Never point one cafe's tills at another cafe's channel: its releases
//!   carry the other cafe's name.
//! - `ALPHA_POS_SMART_COIN=off`: a cafe without the Smart Coin programme: the
//!   member slot is hidden from the start.
//!
//! Without the variables the build is Smart Food's.

/// The cafe's name on a fresh install.
pub const NAME: &str = match option_env!("ALPHA_POS_BRAND") {
    Some(name) => name,
    None => "Smart Food",
};

/// Where this cafe's updates are announced; empty = updates off.
pub const UPDATE_URL: &str = match option_env!("ALPHA_POS_UPDATE_URL") {
    Some(url) => url,
    None => "https://pos.smartfood.work/alpha-pos/updates/manifest.json",
};

/// Whether this cafe runs Smart Coin.
pub fn smart_coin() -> bool {
    !matches!(option_env!("ALPHA_POS_SMART_COIN"), Some(v) if v.eq_ignore_ascii_case("off") || v == "0" || v.eq_ignore_ascii_case("false"))
}
