# Legal Notes and Risk Disclosure

This document summarizes public legal research relevant to memory-only bug-fix patchers and patch-only distribution models. It is informational research only and is NOT legal advice.

## EULA and account risk

Using this tool against a live online game client violates typical End User License Agreements (EULAs) prohibiting client modification. Publishers enforce EULA terms as contract remedies, including permanent account bans, regardless of whether a local change infringes copyright. A disclaimer informs the user of that risk and does not eliminate it. Do not run this tool against live servers unless you work for the publisher or hold written permission.

## Summary of relevant legal precedent and statutory context

- United States:
  - Lewis Galoob Toys, Inc. v. Nintendo of America, Inc., 964 F.2d 965 (9th Cir. 1992): temporary in-memory modifications (Game Genie) that do not incorporate protected work in a concrete or permanent form did not create an infringing derivative work.
  - MDY Industries, LLC v. Blizzard Entertainment, Inc., 629 F.3d 928 (9th Cir. 2010): players are licensees rather than owners under 17 U.S.C. 117 (see also Vernor v. Autodesk, Inc., 621 F.3d 1102 (9th Cir. 2010)); breaching a license covenant is contract breach rather than copyright infringement unless tied to an exclusive copyright right, while evading anti-cheat triggered anti-circumvention liability under DMCA 17 U.S.C. 1201(a)(2), and tortious interference with contract was remanded for trial.
  - Davidson & Associates v. Jung, 422 F.3d 630 (8th Cir. 2005): EULA anti-reverse-engineering clauses were held enforceable against parties who agreed to them.
- European Union:
  - EU Software Directive 2009/24/EC (Article 5(1) and Recital 13) and Top System SA v. Belgian State (CJEU Case C-13/20, 2021): a lawful acquirer may correct errors affecting a program's intended use, subject to contractual conditions where applicable.
  - Sony Computer Entertainment Europe Ltd v. Datel Design and Development Ltd (CJEU Case C-159/23, 2024): altering variable data stored transiently in RAM without modifying the underlying source or object code falls outside the copyright protection of computer programs under Directive 2009/24/EC.
- Canada:
  - Copyright Act (R.S.C., 1985, c. C-42), s. 30.6 permits adaptation for compatibility with a particular computer for one's own use (not a general bug-fix right); s. 41.1 prohibits circumventing technological protection measures (Nintendo of America Inc. v. King / Go Cyber Shopping, 2017 FC 246).
- Patch-only distribution model (ReVanced / Morphe):
  - Distributing standalone patch recipes applied locally to a user's own copy avoids redistributing the publisher's binary, assets, or trademarks, but does not remove contract/EULA, derived-code, or platform takedown risks.

## Operational boundaries of this repository

1. Memory-only runtime patching: zero files on disk are modified, and zero game code, bytecode, or assets are stored or redistributed in this repository.
2. Zero anti-cheat evasion: the tool explicitly scans for known anti-cheat modules and refuses to attach if any are detected.
3. Bug and performance fixes only: no automation, no feature unlocks, no license bypasses, and no gameplay advantage.
4. Free, open source (MIT), non-commercial, with no publisher trademarks in the project name.
5. Publisher notice and takedown compliance: this tool is built to help Fenris reproduce and verify client-side performance fixes. If Fenris or any rights holder requests removal or asks us to disable a manifest or take down this repository, we will comply promptly.
