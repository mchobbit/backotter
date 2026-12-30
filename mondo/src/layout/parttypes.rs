//! fdisk's names of the GPT partition types.  `fdisk -l` prints only the name of
//! a type, but it takes the GUID to make such a partition again.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeGuess {
    One(&'static str),
    /// What the name stood for in one version or another.  No name in the table
    /// needs this yet.
    Several(&'static [&'static str]),
    /// The table doesn't have the name.  This includes `unknown`, which fdisk
    /// prints for a GUID it has no name for.
    Unknown,
}

/// The GUIDs NAME can mean, in lower case.  NAME is as fdisk prints it: case
/// and white space count.
pub fn gpt(name: &str) -> TypeGuess {
    match TYPES.iter().find(|(known, _)| *known == name) {
        Some((_, guid)) => TypeGuess::One(guid),
        None => TypeGuess::Unknown,
    }
}

/// libfdisk's own table, of util-linux 2.41, in its order.  To compare:
/// `sfdisk --label gpt --list-types` prints it under a heading, with the GUID
/// first and mostly in capitals.  The tables of 2.38 to 2.40 are parts of this
/// one: the same names for the same GUIDs.
#[rustfmt::skip]
const TYPES: [(&str, &str); 222] = [
    ("EFI System",                             "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"),
    ("MBR partition scheme",                   "024dee41-33e7-11d3-9d69-0008c781f39f"),
    ("Intel Fast Flash",                       "d3bfe2de-3daf-11df-ba40-e3a556d89593"),
    ("BIOS boot",                              "21686148-6449-6e6f-744e-656564454649"),
    ("Sony boot partition",                    "f4019732-066e-4e12-8273-346c5641494f"),
    ("Lenovo boot partition",                  "bfbfafe7-a34f-448a-9a5b-6213eb736c22"),
    ("PowerPC PReP boot",                      "9e1a2d38-c612-4316-aa26-8b49521e5a8b"),
    ("ONIE boot",                              "7412f7d5-a156-4b13-81dc-867174929325"),
    ("ONIE config",                            "d4e6e2cd-4469-46f3-b5cb-1bff57afc149"),

    ("Microsoft reserved",                     "e3c9e316-0b5c-4db8-817d-f92df00215ae"),
    ("Microsoft basic data",                   "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7"),
    ("Microsoft LDM metadata",                 "5808c8aa-7e8f-42e0-85d2-e1e90434cfb3"),
    ("Microsoft LDM data",                     "af9b60a0-1431-4f62-bc68-3311714a69ad"),
    ("Windows recovery environment",           "de94bba4-06d1-4d40-a16a-bfd50179d6ac"),
    ("IBM General Parallel Fs",                "37affc90-ef7d-4e96-91c3-2d7ae055b174"),
    ("Microsoft Storage Spaces",               "e75caf8f-f680-4cee-afa3-b001e56efc2d"),

    ("HP-UX data",                             "75894c1e-3aeb-11d3-b7c1-7b03a0000000"),
    ("HP-UX service",                          "e2a1e728-32e3-11d6-a682-7b03a0000000"),

    ("Linux swap",                             "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f"),
    ("Linux filesystem",                       "0fc63daf-8483-4772-8e79-3d69d8477de4"),
    ("Linux server data",                      "3b8f8425-20e0-4f3b-907f-1a25a76f98e8"),

    ("Linux root (x86)",                       "44479540-f297-41b2-9af7-d131d5f0458a"),
    ("Linux root (x86-64)",                    "4f68bce3-e8cd-4db1-96e7-fbcaf984b709"),
    ("Linux root (Alpha)",                     "6523f8ae-3eb1-4e2a-a05a-18b695ae656f"),
    ("Linux root (ARC)",                       "d27f46ed-2919-4cb8-bd25-9531f3c16534"),
    ("Linux root (ARM)",                       "69dad710-2ce4-4e3c-b16c-21a1d49abed3"),
    ("Linux root (ARM-64)",                    "b921b045-1df0-41c3-af44-4c6f280d3fae"),
    ("Linux root (IA-64)",                     "993d8d3d-f80e-4225-855a-9daf8ed7ea97"),
    ("Linux root (LoongArch-64)",              "77055800-792c-4f94-b39a-98c91b762bb6"),
    ("Linux root (MIPS-32 LE)",                "37c58c8a-d913-4156-a25f-48b1b64e07f0"),
    ("Linux root (MIPS-64 LE)",                "700bda43-7a34-4507-b179-eeb93d7a7ca3"),
    ("Linux root (HPPA/PARISC)",               "1aacdb3b-5444-4138-bd9e-e5c2239b2346"),
    ("Linux root (PPC)",                       "1de3f1ef-fa98-47b5-8dcd-4a860a654d78"),
    ("Linux root (PPC64)",                     "912ade1d-a839-4913-8964-a10eee08fbd2"),
    ("Linux root (PPC64LE)",                   "c31c45e6-3f39-412e-80fb-4809c4980599"),
    ("Linux root (RISC-V-32)",                 "60d5a7fe-8e7d-435c-b714-3dd8162144e1"),
    ("Linux root (RISC-V-64)",                 "72ec70a6-cf74-40e6-bd49-4bda08e8f224"),
    ("Linux root (S390)",                      "08a7acea-624c-4a20-91e8-6e0fa67d23f9"),
    ("Linux root (S390X)",                     "5eead9a9-fe09-4a1e-a1d7-520d00531306"),
    ("Linux root (TILE-Gx)",                   "c50cdd70-3862-4cc3-90e1-809a8c93ee2c"),

    ("Linux reserved",                         "8da63339-0007-60c0-c436-083ac8230908"),
    ("Linux home",                             "933ac7e1-2eb4-4f13-b844-0e14e2aef915"),
    ("Linux RAID",                             "a19d880f-05fc-4d3b-a006-743f0f84911e"),
    ("Linux LVM",                              "e6d6d379-f507-44c2-a23c-238f2a3df928"),
    ("Linux variable data",                    "4d21b016-b534-45c2-a9fb-5c16e091fd2d"),
    ("Linux temporary data",                   "7ec6f557-3bc5-4aca-b293-16ef5df639d1"),

    ("Linux /usr (x86)",                       "75250d76-8cc6-458e-bd66-bd47cc81a812"),
    ("Linux /usr (x86-64)",                    "8484680c-9521-48c6-9c11-b0720656f69e"),
    ("Linux /usr (Alpha)",                     "e18cf08c-33ec-4c0d-8246-c6c6fb3da024"),
    ("Linux /usr (ARC)",                       "7978a683-6316-4922-bbee-38bff5a2fecc"),
    ("Linux /usr (ARM)",                       "7d0359a3-02b3-4f0a-865c-654403e70625"),
    ("Linux /usr (ARM-64)",                    "b0e01050-ee5f-4390-949a-9101b17104e9"),
    ("Linux /usr (IA-64)",                     "4301d2a6-4e3b-4b2a-bb94-9e0b2c4225ea"),
    ("Linux /usr (LoongArch-64)",              "e611c702-575c-4cbe-9a46-434fa0bf7e3f"),
    ("Linux /usr (MIPS-32 LE)",                "0f4868e9-9952-4706-979f-3ed3a473e947"),
    ("Linux /usr (MIPS-64 LE)",                "c97c1f32-ba06-40b4-9f22-236061b08aa8"),
    ("Linux /usr (HPPA/PARISC)",               "dc4a4480-6917-4262-a4ec-db9384949f25"),
    ("Linux /usr (PPC)",                       "7d14fec5-cc71-415d-9d6c-06bf0b3c3eaf"),
    ("Linux /usr (PPC64)",                     "2c9739e2-f068-46b3-9fd0-01c5a9afbcca"),
    ("Linux /usr (PPC64LE)",                   "15bb03af-77e7-4d4a-b12b-c0d084f7491c"),
    ("Linux /usr (RISC-V-32)",                 "b933fb22-5c3f-4f91-af90-e2bb0fa50702"),
    ("Linux /usr (RISC-V-64)",                 "beaec34b-8442-439b-a40b-984381ed097d"),
    ("Linux /usr (S390)",                      "cd0f869b-d0fb-4ca0-b141-9ea87cc78d66"),
    ("Linux /usr (S390X)",                     "8a4f5770-50aa-4ed3-874a-99b710db6fea"),
    ("Linux /usr (TILE-Gx)",                   "55497029-c7c1-44cc-aa39-815ed1558630"),

    ("Linux root verity (x86)",                "d13c5d3b-b5d1-422a-b29f-9454fdc89d76"),
    ("Linux root verity (x86-64)",             "2c7357ed-ebd2-46d9-aec1-23d437ec2bf5"),
    ("Linux root verity (Alpha)",              "fc56d9e9-e6e5-4c06-be32-e74407ce09a5"),
    ("Linux root verity (ARC)",                "24b2d975-0f97-4521-afa1-cd531e421b8d"),
    ("Linux root verity (ARM)",                "7386cdf2-203c-47a9-a498-f2ecce45a2d6"),
    ("Linux root verity (ARM-64)",             "df3300ce-d69f-4c92-978c-9bfb0f38d820"),
    ("Linux root verity (IA-64)",              "86ed10d5-b607-45bb-8957-d350f23d0571"),
    ("Linux root verity (LoongArch-64)",       "f3393b22-e9af-4613-a948-9d3bfbd0c535"),
    ("Linux root verity (MIPS-32 LE)",         "d7d150d2-2a04-4a33-8f12-16651205ff7b"),
    ("Linux root verity (MIPS-64 LE)",         "16b417f8-3e06-4f57-8dd2-9b5232f41aa6"),
    ("Linux root verity (HPPA/PARISC)",        "d212a430-fbc5-49f9-a983-a7feef2b8d0e"),
    ("Linux root verity (PPC)",                "98cfe649-1588-46dc-b2f0-add147424925"),
    ("Linux root verity (PPC64)",              "9225a9a3-3c19-4d89-b4f6-eeff88f17631"),
    ("Linux root verity (PPC64LE)",            "906bd944-4589-4aae-a4e4-dd983917446a"),
    ("Linux root verity (RISC-V-32)",          "ae0253be-1167-4007-ac68-43926c14c5de"),
    ("Linux root verity (RISC-V-64)",          "b6ed5582-440b-4209-b8da-5ff7c419ea3d"),
    ("Linux root verity (S390)",               "7ac63b47-b25c-463b-8df8-b4a94e6c90e1"),
    ("Linux root verity (S390X)",              "b325bfbe-c7be-4ab8-8357-139e652d2f6b"),
    ("Linux root verity (TILE-Gx)",            "966061ec-28e4-4b2e-b4a5-1f0a825a1d84"),

    ("Linux /usr verity (x86)",                "8f461b0d-14ee-4e81-9aa9-049b6fb97abd"),
    ("Linux /usr verity (x86-64)",             "77ff5f63-e7b6-4633-acf4-1565b864c0e6"),
    ("Linux /usr verity (Alpha)",              "8cce0d25-c0d0-4a44-bd87-46331bf1df67"),
    ("Linux /usr verity (ARC)",                "fca0598c-d880-4591-8c16-4eda05c7347c"),
    ("Linux /usr verity (ARM)",                "c215d751-7bcd-4649-be90-6627490a4c05"),
    ("Linux /usr verity (ARM-64)",             "6e11a4e7-fbca-4ded-b9e9-e1a512bb664e"),
    ("Linux /usr verity (IA-64)",              "6a491e03-3be7-4545-8e38-83320e0ea880"),
    ("Linux /usr verity (LoongArch-64)",       "f46b2c26-59ae-48f0-9106-c50ed47f673d"),
    ("Linux /usr verity (MIPS-32 LE)",         "46b98d8d-b55c-4e8f-aab3-37fca7f80752"),
    ("Linux /usr verity (MIPS-64 LE)",         "3c3d61fe-b5f3-414d-bb71-8739a694a4ef"),
    ("Linux /usr verity (HPPA/PARISC)",        "5843d618-ec37-48d7-9f12-cea8e08768b2"),
    ("Linux /usr verity (PPC)",                "df765d00-270e-49e5-bc75-f47bb2118b09"),
    ("Linux /usr verity (PPC64)",              "bdb528a5-a259-475f-a87d-da53fa736a07"),
    ("Linux /usr verity (PPC64LE)",            "ee2b9983-21e8-4153-86d9-b6901a54d1ce"),
    ("Linux /usr verity (RISC-V-32)",          "cb1ee4e3-8cd0-4136-a0a4-aa61a32e8730"),
    ("Linux /usr verity (RISC-V-64)",          "8f1056be-9b05-47c4-81d6-be53128e5b54"),
    ("Linux /usr verity (S390)",               "b663c618-e7bc-4d6d-90aa-11b756bb1797"),
    ("Linux /usr verity (S390X)",              "31741cc4-1a2a-4111-a581-e00b447d2d06"),
    ("Linux /usr verity (TILE-Gx)",            "2fb4bf56-07fa-42da-8132-6b139f2026ae"),

    ("Linux root verity sign. (x86)",          "5996fc05-109c-48de-808b-23fa0830b676"),
    ("Linux root verity sign. (x86-64)",       "41092b05-9fc8-4523-994f-2def0408b176"),
    ("Linux root verity sign. (Alpha)",        "d46495b7-a053-414f-80f7-700c99921ef8"),
    ("Linux root verity sign. (ARC)",          "143a70ba-cbd3-4f06-919f-6c05683a78bc"),
    ("Linux root verity sign. (ARM)",          "42b0455f-eb11-491d-98d3-56145ba9d037"),
    ("Linux root verity sign. (ARM-64)",       "6db69de6-29f4-4758-a7a5-962190f00ce3"),
    ("Linux root verity sign. (IA-64)",        "e98b36ee-32ba-4882-9b12-0ce14655f46a"),
    ("Linux root verity sign. (LoongArch-64)", "5afb67eb-ecc8-4f85-ae8e-ac1e7c50e7d0"),
    ("Linux root verity sign. (MIPS-32 LE)",   "c919cc1f-4456-4eff-918c-f75e94525ca5"),
    ("Linux root verity sign. (MIPS-64 LE)",   "904e58ef-5c65-4a31-9c57-6af5fc7c5de7"),
    ("Linux root verity sign. (HPPA/PARISC)",  "15de6170-65d3-431c-916e-b0dcd8393f25"),
    ("Linux root verity sign. (PPC)",          "1b31b5aa-add9-463a-b2ed-bd467fc857e7"),
    ("Linux root verity sign. (PPC64)",        "f5e2c20c-45b2-4ffa-bce9-2a60737e1aaf"),
    ("Linux root verity sign. (PPC64LE)",      "d4a236e7-e873-4c07-bf1d-bf6cf7f1c3c6"),
    ("Linux root verity sign. (RISC-V-32)",    "3a112a75-8729-4380-b4cf-764d79934448"),
    ("Linux root verity sign. (RISC-V-64)",    "efe0f087-ea8d-4469-821a-4c2a96a8386a"),
    ("Linux root verity sign. (S390)",         "3482388e-4254-435a-a241-766a065f9960"),
    ("Linux root verity sign. (S390X)",        "c80187a5-73a3-491a-901a-017c3fa953e9"),
    ("Linux root verity sign. (TILE-Gx)",      "b3671439-97b0-4a53-90f7-2d5a8f3ad47b"),

    ("Linux /usr verity sign. (x86)",          "974a71c0-de41-43c3-be5d-5c5ccd1ad2c0"),
    ("Linux /usr verity sign. (x86-64)",       "e7bb33fb-06cf-4e81-8273-e543b413e2e2"),
    ("Linux /usr verity sign. (Alpha)",        "5c6e1c76-076a-457a-a0fe-f3b4cd21ce6e"),
    ("Linux /usr verity sign. (ARC)",          "94f9a9a1-9971-427a-a400-50cb297f0f35"),
    ("Linux /usr verity sign. (ARM)",          "d7ff812f-37d1-4902-a810-d76ba57b975a"),
    ("Linux /usr verity sign. (ARM-64)",       "c23ce4ff-44bd-4b00-b2d4-b41b3419e02a"),
    ("Linux /usr verity sign. (IA-64)",        "8de58bc2-2a43-460d-b14e-a76e4a17b47f"),
    ("Linux /usr verity sign. (LoongArch-64)", "b024f315-d330-444c-8461-44bbde524e99"),
    ("Linux /usr verity sign. (MIPS-32 LE)",   "3e23ca0b-a4bc-4b4e-8087-5ab6a26aa8a9"),
    ("Linux /usr verity sign. (MIPS-64 LE)",   "f2c2c7ee-adcc-4351-b5c6-ee9816b66e16"),
    ("Linux /usr verity sign. (HPPA/PARISC)",  "450dd7d1-3224-45ec-9cf2-a43a346d71ee"),
    ("Linux /usr verity sign. (PPC)",          "7007891d-d371-4a80-86a4-5cb875b9302e"),
    ("Linux /usr verity sign. (PPC64)",        "0b888863-d7f8-4d9e-9766-239fce4d58af"),
    ("Linux /usr verity sign. (PPC64LE)",      "c8bfbd1e-268e-4521-8bba-bf314c399557"),
    ("Linux /usr verity sign. (RISC-V-32)",    "c3836a13-3137-45ba-b583-b16c50fe5eb4"),
    ("Linux /usr verity sign. (RISC-V-64)",    "d2f9000a-7a18-453f-b5cd-4d32f77a7b32"),
    ("Linux /usr verity sign. (S390)",         "17440e4f-a8d0-467f-a46e-3912ae6ef2c5"),
    ("Linux /usr verity sign. (S390X)",        "3f324816-667b-46ae-86ee-9b0c0c6c11b4"),
    ("Linux /usr verity sign. (TILE-Gx)",      "4ede75e2-6ccc-4cc8-b9c7-70334b087510"),

    ("Linux extended boot",                    "bc13c2ff-59e6-4262-a352-b275fd6f7172"),
    ("Linux user's home",                      "773f91ef-66d4-49b5-bd83-d683bf40ad16"),

    ("FreeBSD data",                           "516e7cb4-6ecf-11d6-8ff8-00022d09712b"),
    ("FreeBSD boot",                           "83bd6b9d-7f41-11dc-be0b-001560b84f0f"),
    ("FreeBSD swap",                           "516e7cb5-6ecf-11d6-8ff8-00022d09712b"),
    ("FreeBSD UFS",                            "516e7cb6-6ecf-11d6-8ff8-00022d09712b"),
    ("FreeBSD ZFS",                            "516e7cba-6ecf-11d6-8ff8-00022d09712b"),
    ("FreeBSD Vinum",                          "516e7cb8-6ecf-11d6-8ff8-00022d09712b"),

    ("Apple HFS/HFS+",                         "48465300-0000-11aa-aa11-00306543ecac"),
    ("Apple APFS",                             "7c3457ef-0000-11aa-aa11-00306543ecac"),
    ("Apple UFS",                              "55465300-0000-11aa-aa11-00306543ecac"),
    ("Apple RAID",                             "52414944-0000-11aa-aa11-00306543ecac"),
    ("Apple RAID offline",                     "52414944-5f4f-11aa-aa11-00306543ecac"),
    ("Apple boot",                             "426f6f74-0000-11aa-aa11-00306543ecac"),
    ("Apple label",                            "4c616265-6c00-11aa-aa11-00306543ecac"),
    ("Apple TV recovery",                      "5265636f-7665-11aa-aa11-00306543ecac"),
    ("Apple Core storage",                     "53746f72-6167-11aa-aa11-00306543ecac"),
    ("Apple Silicon boot",                     "69646961-6700-11aa-aa11-00306543ecac"),
    ("Apple Silicon recovery",                 "52637672-7900-11aa-aa11-00306543ecac"),

    ("Solaris boot",                           "6a82cb45-1dd2-11b2-99a6-080020736631"),
    ("Solaris root",                           "6a85cf4d-1dd2-11b2-99a6-080020736631"),
    ("Solaris /usr & Apple ZFS",               "6a898cc3-1dd2-11b2-99a6-080020736631"),
    ("Solaris swap",                           "6a87c46f-1dd2-11b2-99a6-080020736631"),
    ("Solaris backup",                         "6a8b642b-1dd2-11b2-99a6-080020736631"),
    ("Solaris /var",                           "6a8ef2e9-1dd2-11b2-99a6-080020736631"),
    ("Solaris /home",                          "6a90ba39-1dd2-11b2-99a6-080020736631"),
    ("Solaris alternate sector",               "6a9283a5-1dd2-11b2-99a6-080020736631"),
    ("Solaris reserved 1",                     "6a945a3b-1dd2-11b2-99a6-080020736631"),
    ("Solaris reserved 2",                     "6a9630d1-1dd2-11b2-99a6-080020736631"),
    ("Solaris reserved 3",                     "6a980767-1dd2-11b2-99a6-080020736631"),
    ("Solaris reserved 4",                     "6a96237f-1dd2-11b2-99a6-080020736631"),
    ("Solaris reserved 5",                     "6a8d2ac7-1dd2-11b2-99a6-080020736631"),

    ("NetBSD swap",                            "49f48d32-b10e-11dc-b99b-0019d1879648"),
    ("NetBSD FFS",                             "49f48d5a-b10e-11dc-b99b-0019d1879648"),
    ("NetBSD LFS",                             "49f48d82-b10e-11dc-b99b-0019d1879648"),
    ("NetBSD concatenated",                    "2db519c4-b10f-11dc-b99b-0019d1879648"),
    ("NetBSD encrypted",                       "2db519ec-b10f-11dc-b99b-0019d1879648"),
    ("NetBSD RAID",                            "49f48daa-b10e-11dc-b99b-0019d1879648"),

    ("ChromeOS kernel",                        "fe3a2a5d-4f32-41a7-b725-accc3285a309"),
    ("ChromeOS root fs",                       "3cb8e202-3b7e-47dd-8a3c-7ff2a13cfcec"),
    ("ChromeOS reserved",                      "2e0a753d-9e48-43b0-8337-b15192cb1b5e"),
    ("ChromeOS firmware",                      "cab6e88e-abf3-4102-a07a-d4bb9be3c1d3"),
    ("ChromeOS miniOS",                        "09845860-705f-4bb5-b16c-8a8a099caf52"),
    ("ChromeOS hibernate",                     "3f0f8318-f146-4e6b-8222-c28c8f02e0d5"),

    ("MidnightBSD data",                       "85d5e45a-237c-11e1-b4b3-e89a8f7fc3a7"),
    ("MidnightBSD boot",                       "85d5e45e-237c-11e1-b4b3-e89a8f7fc3a7"),
    ("MidnightBSD swap",                       "85d5e45b-237c-11e1-b4b3-e89a8f7fc3a7"),
    ("MidnightBSD UFS",                        "0394ef8b-237e-11e1-b4b3-e89a8f7fc3a7"),
    ("MidnightBSD ZFS",                        "85d5e45d-237c-11e1-b4b3-e89a8f7fc3a7"),
    ("MidnightBSD Vinum",                      "85d5e45c-237c-11e1-b4b3-e89a8f7fc3a7"),

    ("Ceph Journal",                           "45b0969e-9b03-4f30-b4c6-b4b80ceff106"),
    ("Ceph Encrypted Journal",                 "45b0969e-9b03-4f30-b4c6-5ec00ceff106"),
    ("Ceph OSD",                               "4fbd7e29-9d25-41b8-afd0-062c0ceff05d"),
    ("Ceph crypt OSD",                         "4fbd7e29-9d25-41b8-afd0-5ec00ceff05d"),
    ("Ceph disk in creation",                  "89c57f98-2fe5-4dc0-89c1-f3ad0ceff2be"),
    ("Ceph crypt disk in creation",            "89c57f98-2fe5-4dc0-89c1-5ec00ceff2be"),

    ("VMware VMFS",                            "aa31e02a-400f-11db-9590-000c2911d1b8"),
    ("VMware Diagnostic",                      "9d275380-40ad-11db-bf97-000c2911d1b8"),
    ("VMware Virtual SAN",                     "381cfccc-7288-11e0-92ee-000c2911d0b2"),
    ("VMware Virsto",                          "77719a0c-a4a0-11e3-a47e-000c29745a24"),
    ("VMware Reserved",                        "9198effc-31c0-11db-8f78-000c2911d1b8"),

    ("OpenBSD data",                           "824cc7a0-36a8-11e3-890a-952519ad3f61"),
    ("QNX6 file system",                       "cef5a9ad-73bc-4601-89f3-cdeeeee321a1"),
    ("Plan 9 partition",                       "c91818f9-8025-47af-89d2-f030d7000c2c"),
    ("HiFive FSBL",                            "5b193300-fc78-40cd-8002-e86c45580b47"),
    ("HiFive BBL",                             "2e54b353-1271-4842-806f-e436d6af6985"),
    ("Haiku BFS",                              "42465331-3ba3-10f1-802a-4861696b7521"),
    ("Marvell Armada 3700 Boot partition",     "6828311a-ba55-42a4-bcde-a89bb5edecae"),

    ("DragonFlyBSD Label32",                   "9d087404-1ca5-11dc-8817-01301bb8a9f5"),
    ("DragonFlyBSD Swap",                      "9d58fdbd-1ca5-11dc-8817-01301bb8a9f5"),
    ("DragonFlyBSD UFS1",                      "9d94ce7c-1ca5-11dc-8817-01301bb8a9f5"),
    ("DragonFlyBSD Vinum",                     "9dd4478f-1ca5-11dc-8817-01301bb8a9f5"),
    ("DragonFlyBSD CCD",                       "dbd5211b-1ca5-11dc-8817-01301bb8a9f5"),
    ("DragonFlyBSD Label64",                   "3d48ce54-1d16-11dc-8696-01301bb8a9f5"),
    ("DragonFlyBSD Legacy",                    "bd215ab2-1d16-11dc-8696-01301bb8a9f5"),
    ("DragonFlyBSD HAMMER",                    "61dc63ac-6e38-11dc-8513-01301bb8a9f5"),
    ("DragonFlyBSD HAMMER2",                   "5cbb9ad1-862d-11dc-a94d-01301bb8a9f5"),

    ("U-Boot environment",                     "3de21764-95bd-54bd-a5c3-4abe786f38a8"),
    ("Atari TOS basic data",                   "734e5afe-f61a-11e6-bc64-92361f002671"),
    ("Atari TOS raw data (XHDI)",              "35540011-b055-499f-842d-c69aeca357b7"),
    ("Minix filesystem",                       "481b2a38-0561-420b-b72a-f1c4988efc16"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::fs::{self, File};
    use std::process::Command;

    #[test]
    fn every_name_has_one_guid_of_its_own() {
        // autorewritten
        let names: BTreeSet<_> = TYPES.iter().map(|t| t.0).collect();
        let guids: BTreeSet<_> = TYPES.iter().map(|t| t.1).collect();
        assert_eq!((names.len(), guids.len()), (TYPES.len(), TYPES.len()));
        for (name, guid) in TYPES {
            let groups: Vec<_> = guid.split('-').map(str::len).collect();
            assert_eq!(groups, [8, 4, 4, 4, 12], "{name}");
            let lower_hex = |c| matches!(c, '0'..='9' | 'a'..='f' | '-');
            assert!(guid.chars().all(lower_hex), "{name}");
            assert_eq!(gpt(name), TypeGuess::One(guid));
        }
    }

    #[test]
    fn the_names_in_the_real_logs() {
        // autorewritten
        for (name, guid) in [
            ("EFI System", "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"),
            ("Linux filesystem", "0fc63daf-8483-4772-8e79-3d69d8477de4"),
            ("BIOS boot", "21686148-6449-6e6f-744e-656564454649"),
            (
                "Linux extended boot",
                "bc13c2ff-59e6-4262-a352-b275fd6f7172",
            ),
            ("Linux LVM", "e6d6d379-f507-44c2-a23c-238f2a3df928"),
        ] {
            assert_eq!(gpt(name), TypeGuess::One(guid), "{name}");
        }
    }

    #[test]
    fn any_other_text_is_unknown() {
        // autorewritten
        for name in [
            "unknown",
            "",
            "BIOS",
            "linux lvm",
            "Linux LVM ",
            "Linux LVM\n",
            " Linux LVM",
            "Linux  LVM",
            "e6d6d379-f507-44c2-a23c-238f2a3df928",
        ] {
            assert_eq!(gpt(name), TypeGuess::Unknown, "{name:?}");
        }
    }

    /// A slip in the table (a digit, two GUIDs swapped, a row lost or moved)
    /// shows here on any machine, by the FNV-1a hash of all rows.
    #[test]
    fn no_row_has_changed() {
        // autorewritten
        let rows = TYPES.map(|(name, guid)| format!("{name}\t{guid}\n"));
        let hash = rows.concat().bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        assert_eq!(
            hash, 0xf1c6_e933_2463_8588,
            "the table has changed.  If you meant it: see that the tests below pass \
             with the fdisk the table is from, then put {hash:#x} here"
        );
    }

    const SFDISK: &str = "/sbin/sfdisk";
    const FDISK: &str = "/sbin/fdisk";

    /// PROGRAM's version, like `2.41.5`.  None, and a word about it, if there is no
    /// such program here or it isn't util-linux's.
    fn util_linux(program: &str) -> Option<String> {
        let said = Command::new(program).arg("--version").output();
        let said = said.map_or(String::new(), |o| String::from_utf8(o.stdout).unwrap());
        let version = said.split_once("util-linux ").map(|(_, v)| v.trim().into());
        if version.is_none() {
            eprintln!("no {program} of util-linux here: not compared");
        }
        version
    }

    /// The installed libfdisk may have types that the table lacks.  If one of them
    /// has a name of ours, that name is `Several`.
    #[test]
    fn no_name_has_another_guid_here() {
        // autorewritten
        let Some(version) = util_linux(SFDISK) else {
            return;
        };
        let mut sfdisk = Command::new(SFDISK);
        sfdisk.args(["--label", "gpt", "--list-types"]);
        let list = sfdisk.env("LC_ALL", "C").output().unwrap(); // the names are translated
        let list = String::from_utf8(list.stdout).unwrap();
        assert!(list.contains("  EFI System\n"), "{list}");
        for (guid, name) in list.lines().filter_map(|l| l.split_once("  ")) {
            if let TypeGuess::One(ours) = gpt(name) {
                assert_eq!(guid.to_lowercase(), ours, "{name} in {version}");
            }
        }
    }

    /// There and back: sfdisk makes a partition of each type in a file, `fdisk -l`
    /// names it, and `gpt` finds the GUID again by that name.
    #[test]
    fn the_installed_fdisk_says_the_same() {
        // autorewritten
        let (Some(_), Some(version)) = (util_linux(SFDISK), util_linux(FDISK)) else {
            return;
        };

        let dir = std::env::temp_dir().join(format!("bko-mondo-types-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let [disk, script] = ["disk", "script"].map(|name| dir.join(name));
        File::create(&disk).unwrap().set_len(1 << 30).unwrap();
        let parts = TYPES.map(|(_, guid)| format!("size=8, type={guid}\n"));
        let head = format!("label: gpt\ntable-length: {}\n", TYPES.len());
        fs::write(&script, head + &parts.concat()).unwrap();

        let made = Command::new(SFDISK)
            .arg(&disk)
            .stdin(File::open(&script).unwrap())
            .output()
            .unwrap();
        let listed = Command::new(FDISK)
            .args(["-l", "-o", "Type"])
            .arg(&disk)
            .env("LC_ALL", "C") // the names are translated
            .output()
            .unwrap();
        // Before the checks: a failure leaves no file behind.
        fs::remove_dir_all(&dir).unwrap();
        assert!(made.status.success(), "{made:?}");
        let listed = String::from_utf8(listed.stdout).unwrap();
        let mut lines = listed.lines();
        lines.find(|l| *l == "Type").expect("a list of types");
        let names: Vec<_> = lines.collect();
        assert_eq!(names.len(), TYPES.len(), "{listed}");

        let table_is_from_it = version.split('.').take(2).eq(["2", "41"]);
        for ((name, guid), printed) in TYPES.into_iter().zip(names) {
            if table_is_from_it || gpt(printed) != TypeGuess::Unknown {
                assert_eq!(gpt(printed), TypeGuess::One(guid), "{name}: {printed}");
            } else {
                // An older fdisk doesn't know them all; a newer one may rename some.
                eprintln!("{name}: {printed:?} in {version}");
            }
        }
    }
}
