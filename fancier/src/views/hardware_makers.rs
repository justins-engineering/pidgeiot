use crate::Route;
use dioxus::prelude::*;

const PROSE: &str = "text-lg leading-relaxed text-base-content/80";
const LIST: &str = "text-lg leading-relaxed text-base-content/80 ps-6 space-y-3";
const H2: &str = "text-2xl md:text-3xl font-extrabold tracking-tight mb-5";
const STEPS: &str = "text-lg leading-relaxed text-base-content/80 space-y-3";

/// What happens in the Linux update recording, by minutes and seconds into the video.
const LINUX_UPDATE_STEPS: [(&str, &str); 7] = [
  (
    "0:40",
    "Version 1.1 is assigned to the device in the dashboard.",
  ),
  (
    "0:59",
    "The device has installed 1.1 to its second slot, rebooted into it and checked in. That is 25 seconds after 1.1 was assigned.",
  ),
  (
    "1:36",
    "Version 1.2 is assigned. I broke 1.2 on purpose so the daemon can't start.",
  ),
  (
    "1:51",
    "The device boots 1.2, the daemon fails to start and the device never checks in.",
  ),
  (
    "2:07",
    "After 90 seconds with no check-in, the device reboots into 1.1 by itself.",
  ),
  (
    "2:18",
    "The dashboard shows rolled_back. The device is running 1.1 again, and 1.2 is still the version assigned to it. That is 128 seconds after 1.2 was assigned.",
  ),
  ("2:46", "The device's own record of both updates."),
];

#[component]
pub fn HardwareMakersPage() -> Element {
  rsx! {
    section { id: "hardware-makers-hero",
      class: "px-4 md:px-10 pt-16 pb-12 bg-base-200 border-b border-base-300",
      div { class: "max-w-4xl mx-auto",
        h1 { class: "text-4xl md:text-6xl font-extrabold tracking-tight text-pretty",
          "For hardware makers"
        }
        p { class: "mt-6 text-xl md:text-2xl leading-relaxed text-base-content/80 text-pretty",
          "I'm Justin Forgue, an embedded engineer in West Springfield, MA. I build PidgeIoT, an open-source device management platform."
        }
        p { class: "mt-4 {PROSE} text-pretty",
          "You make a product with a computer in it, like a sign or an intercom. Your customers have units at many sites, and they ask you how to watch or update them without a site visit."
        }
      }
    }

    section { id: "hardware-makers-offer", class: "px-4 md:px-10 pt-14",
      div { class: "max-w-4xl mx-auto space-y-4",
        h2 { class: H2, "What I'm offering" }
        p { class: PROSE,
          "Paid integration. I get PidgeIoT running on your product and prove it on your own unit."
        }
        ul { class: "{LIST} list-disc",
          li { "On embedded Linux, it's a small daemon on your device." }
          li {
            "On an RTOS, it's built into your firmware, the way my own signs run it. The library is for Zephyr today. If you use a different RTOS, tell me which one and I'll tell you if I can port it."
          }
        }
        p { class: PROSE,
          "After the integration you pick a plan, and each unit you ship is one device on it. A unit counts only in a month it reports in, so units still in your warehouse don't count. Plans and prices are on "
          Link { class: "link link-secondary", to: Route::PricingPage {}, "the pricing page" }
          "."
        }
      }
    }

    section { id: "hardware-makers-included", class: "px-4 md:px-10 pt-14",
      div { class: "max-w-4xl mx-auto",
        h2 { class: H2, "What you get" }
        ul { class: "{LIST} list-disc",
          li {
            "You see every unit in one place, from anywhere, without being on the same network as the device."
          }
          li {
            "You see which units are online and which have stopped reporting, and an alert can email you when one stops."
          }
          li {
            "Change a setting remotely and see what the unit applied. On Linux, connecting the daemon to your own software's settings is part of the integration."
          }
          li {
            "Each of your customers can have their own login and see only their own units. Each customer gets an organization of their own, with its own plan, and you join each one so you see them all."
          }
        }
      }
    }

    section { id: "hardware-makers-firmware-updates", class: "px-4 md:px-10 pt-14",
      div { class: "max-w-4xl mx-auto space-y-4",
        h2 { class: H2, "Remote firmware updates" }
        p { class: PROSE, "On Zephyr, PidgeIoT sends firmware updates over the air today." }
        p { class: PROSE,
          "On Linux, I built updates with rollback into the daemon, and they run on a test image. They aren't released yet, so that code isn't on GitHub. Here is one take of an update and a rollback. The waiting is sped up to 8x, and the clock at the top right shows the real time. The seconds in the list under the video are real time too."
        }
        figure { class: "my-8",
          // Served as is from public/, like the story media.
          video {
            class: "w-full h-auto rounded-2xl border border-base-content/10 shadow-lg",
            src: "/hardware-makers/linux-update-rollback.mp4",
            poster: "/hardware-makers/linux-update-rollback-poster.jpg",
            width: 1600,
            height: 900,
            controls: true,
            playsinline: true,
            preload: "none",
            aria_label: "Screen recording: the PidgeIoT dashboard beside an emulated Linux device's console. The device installs version 1.1 and checks in. Then it gets a broken 1.2 and goes back to 1.1 by itself.",
          }
          figcaption { class: "mt-3 text-center text-sm text-base-content/70 leading-relaxed",
            "The device is emulated. The dashboard is on the left and the device's console is on the right."
          }
        }
        ul { class: STEPS,
          for (at, step) in LINUX_UPDATE_STEPS {
            li {
              span { class: "font-mono font-semibold me-3", "{at}" }
              "{step}"
            }
          }
        }
        p { class: PROSE,
          "The recording shows a test setup. The device is an emulated x86 board (QEMU) with two system slots, running on my PC, and RAUC does the install. The backend is PidgeIoT's dev stack on the same PC. The production service isn't involved, and a script makes the clicks. Production only takes firmware uploads up to 2 MiB today. This image is 51 MiB, so it wouldn't upload there. I set the wait to 90 seconds to keep the video short."
        }
      }
    }

    section { id: "hardware-makers-in-the-field", class: "px-4 md:px-10 pt-14",
      div { class: "max-w-4xl mx-auto space-y-4",
        h2 { class: H2, "Where it runs today" }
        p { class: PROSE,
          "I run "
          Link {
            class: "link link-secondary",
            to: Route::StoryPage { slug: "departure-board".to_string() },
            "three solar bus signs"
          }
          " in western Massachusetts on PidgeIoT today, and I'm working on the same thing with another sign maker."
        }
        p { class: PROSE,
          "The platform, the Zephyr library and the Linux daemon are open source under AGPL-3.0, so you can "
          a {
            class: "link link-secondary",
            href: "https://github.com/justins-engineering",
            target: "_blank",
            rel: "noopener noreferrer",
            "read the code"
          }
          " before you write to me. I also offer commercial licenses to hardware makers."
        }
      }
    }

    section { id: "hardware-makers-start", class: "px-4 md:px-10 pt-14",
      div { class: "max-w-4xl mx-auto",
        h2 { class: H2, "How it starts" }
        ol { class: "{LIST} list-decimal",
          li { "Send me a message and tell me what your product runs." }
          li {
            "Then we put PidgeIoT on one unit on your bench to see if it fits."
          }
          li { "If it fits, I quote the integration before I start." }
        }
      }
    }

    section { id: "hardware-makers-contact", class: "px-4 md:px-10 pt-14 pb-24",
      div { class: "max-w-4xl mx-auto",
        a { class: "btn btn-primary btn-lg font-bold", href: "mailto:ops@jes.contact",
          "Email me about your product"
        }
        p { class: "mt-5 {PROSE}",
          "Or call me at "
          a { class: "link link-secondary whitespace-nowrap", href: "tel:+14133456759",
            "+1 413-345-6759"
          }
          ". Justin Forgue, Justin's Engineering Services LLC."
        }
      }
    }
  }
}
