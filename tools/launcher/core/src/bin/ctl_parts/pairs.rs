//! x86sim-ctl pairs: a watch paired with an iPhone (core pairs.rs); the arguments, output and exit status of the old
//! cli/libexec/pairs.py.
use x86sim_core::pairs;
use x86sim_core::pyjson;

const DOC: &str = r#"x86Sim: a watch paired with an iPhone, as simctl's pair / unpair / pair_activate / list pairs.

  pair <watch> <phone>       pair them; prints the new pair's UUID. The pair becomes the phone's active one.
  unpair <pair UUID>         remove the pair
  pair_activate <pair UUID>  make it the phone's active pair (its other pairs inactive)
  pair_set <pair UUID> --together on|off
                             boot and stop the pair's two devices together (default on: starting either device of the
                             phone's active pair starts the other, stopping one stops the other; tools/launcher core
                             pairs.rs does it for every start and stop: launcher, x86sim serve, MCP, x86sim-aot sim)
  list [--json]              the pairs: "(active|inactive, connected|disconnected)", the watch and the phone

<watch> / <phone>: a device's name, folder (var/device-a64-NAME), path or UDID. A watch is in one pair at most; a
phone can have several, one of them active. As simctl's, this only records the pair (Apple's device_set.plist
DevicePairs, here var/device_pairs.json); the devices pair when they boot (boot-a64.sh's com.x86sim.pairsimhost,
host/pairsimhost), each boot of the pair as on a Mac. Unlike Apple's, a change reaches a booted device only at its next
boot. The NanoRegistry pairing a device keeps in its data outlives an unpair until that device's next boot, which
removes it ("remove pairs that are no longer paired by the host", as CoreSimulatorBridge does).
"#;

const USAGE: &str = "usage: x86sim pair <watch> <phone> | unpair <pair> | pair_activate <pair> | pair_set <pair> --together on|off | list pairs [--json]";

fn die(msg: impl std::fmt::Display) -> i32 {
    eprintln!("x86sim: {msg}");
    2
}

fn done(r: anyhow::Result<()>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => die(e),
    }
}

pub fn main(a: Vec<String>) -> i32 {
    if a.is_empty() || matches!(a[0].as_str(), "-h" | "--help" | "help") {
        println!("{DOC}");
        return 0;
    }
    match (a[0].as_str(), a.len()) {
        ("pair", 3) => match pairs::pair_devices(&a[1], &a[2]) {
            Ok(id) => {
                println!("{id}");
                0
            }
            Err(e) => die(e),
        },
        ("unpair", 2) => done(pairs::unpair(&a[1])),
        ("pair_activate", 2) => done(pairs::activate(&a[1])),
        ("pair_set", n) if n >= 2 => match pairs::set_from_args(&a[1], &a[2..]) {
            Ok(()) => 0,
            Err(Some(e)) => die(e),
            Err(None) => die("usage: x86sim pair_set <pair> --together on|off"),
        },
        ("list", _) => {
            let info = pairs::pairs_info();
            if a[1..].iter().any(|x| x == "--json" || x == "-j") {
                println!("{}", pyjson::dumps(&pyjson::dict([("pairs", info)]), Some(1)));
            } else {
                print!("{}", pairs::list_text(&info));
            }
            0
        }
        ("boot-env", 2) => {
            println!("{}", pairs::boot_env(&a[1]));
            0
        }
        _ => die(USAGE),
    }
}
