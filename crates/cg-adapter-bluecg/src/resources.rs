use cg_adapter_api::ResourceProfile;

/// The BlueCG client constructs 108 filename slots and opens enabled slots in
/// this order. Later files replace earlier entries in the lookup table.
pub const BLUECG_RESOURCES: ResourceProfile = ResourceProfile {
    id: "bluecg-2026-12",
    graphic_info_paths: &[
        "bin/GraphicInfo_66.bin",
        "bin/GraphicInfoEX_5.bin",
        "bin/GraphicInfoV2_1.bin",
        "bin/GraphicInfoV3_19.bin",
        "bin/Puk2/GraphicInfo_PUK2_2.bin",
        "bin/Puk3/Graphicinfo_PUK3_1.bin",
        "bin/GraphicInfo_Joy_54.bin",
        "bin/GraphicInfo_Joy_EX_9.bin",
        "bin/GraphicInfo_Joy_CH1.bin",
        "bin/ga/graphicinfo_ga_1.bin",
        "bin/ga/graphicinfo_ga_10.bin",
        "bin/ga/graphicinfo_ga_99.bin",
    ],
};
