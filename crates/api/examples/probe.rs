//! Talks to a real till: `cargo run -p alpha-pos-api --example probe -- http://127.0.0.1:18100 <user_id> <pin>`
use alpha_pos_api::{OrderQuery, Till, live};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let base = args.get(1).map(String::as_str).unwrap_or("http://127.0.0.1:18100");
    let user: i64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(43);
    let pin = args.get(3).map(String::as_str).unwrap_or("2580");
    let till = Till::new(base, "probe");
    let t = Instant::now();
    println!("health   {:?}  ({} ms)", till.health(), t.elapsed().as_millis());
    let t = Instant::now();
    let staff = till.staff().unwrap();
    println!("staff    {} people ({} ms)", staff.len(), t.elapsed().as_millis());
    let t = Instant::now();
    let login = till.login(user, pin).unwrap();
    println!(
        "login    {:?} {:?} shift={:?} ({} ms)",
        login.user.role,
        login.user.first_name,
        login.active_shift.as_ref().map(|s| s.id),
        t.elapsed().as_millis()
    );
    let t = Instant::now();
    let cats = till.categories().unwrap();
    let prods = till.products().unwrap();
    println!("menu     {} categories, {} products ({} ms)", cats.len(), prods.len(), t.elapsed().as_millis());
    let zero = prods.iter().filter(|p| p.price.is_zero()).count();
    println!("         {} products cost 0 (gift lines)", zero);
    let pm = till.payment_methods().unwrap();
    println!("pay      {:?}", pm.iter().map(|m| format!("{}={}", m.code, m.label)).collect::<Vec<_>>());
    let shift = till.current_shift().unwrap();
    println!("shift    {:?}", shift.as_ref().map(|s| (s.id, s.total_orders, s.total_revenue, s.expected_cash)));
    let (orders, pg) = till.orders(&OrderQuery { payment_status: Some("UNPAID"), page: 1, per_page: 20, ..Default::default() }).unwrap();
    println!("orders   {} unpaid on page 1 of {}", orders.len(), pg.total_pages);
    let t = Instant::now();
    match till.member_by_phone("901234567") {
        Ok(m) => println!("member   phone={} online={} found={:?} ({} ms)", m.phone, m.online, m.coins.as_ref().map(|c| c.found), t.elapsed().as_millis()),
        Err(e) => println!("member   error: {e} code={:?}", e.code()),
    }
    let _h = live::listen(base, "/ws/orders/", |e| println!("live     {e:?}"));
    std::thread::sleep(Duration::from_secs(2));
    till.logout().ok();
}
