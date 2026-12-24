use crate::Route;
use dioxus::prelude::*;

const PROSE: &str = "text-lg leading-relaxed text-base-content/80";
const LIST: &str = "text-lg leading-relaxed text-base-content/80 ps-6 space-y-3";
const H2: &str = "text-2xl md:text-3xl font-extrabold tracking-tight mb-5";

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
          "After the integration, each unit you ship is one device on a plan. You choose who holds it. You can hold one plan for every unit, or each of your customers can hold their own. A unit counts only in a month it reports in, so units still in your warehouse don't count. Plans and prices are on "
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
            "If your customers hold their own plans, from the Builder plan up, each one gets an organization and a login of their own and sees only their own units, and you belong to each one so you see them all. If you hold one plan for every unit, the units are in your organization and only you and your staff sign in. Logins for your customers under your own plan are under development."
          }
        }
      }
    }

    section { id: "hardware-makers-firmware-updates", class: "px-4 md:px-10 pt-14",
      div { class: "max-w-4xl mx-auto space-y-4",
        h2 { class: H2, "Remote firmware updates" }
        p { class: PROSE, "On Zephyr, PidgeIoT sends firmware updates over the air today." }
        p { class: PROSE,
          "On Linux, I built updates with rollback into the daemon, and they run on a test image. They aren't released yet, and the code is in the pigeond repo's pull requests on GitHub."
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
        p { class: PROSE,
          "The architecture page has a diagram of how your device reaches the platform and where the data is stored."
        }
        Link {
          class: "btn btn-outline font-bold",
          to: Route::Architecture {},
          "See the architecture"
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
