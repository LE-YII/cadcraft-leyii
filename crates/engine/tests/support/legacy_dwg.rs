/// Original synthetic records, not copied from a customer's drawing. Keep the
/// proxies in the root dictionary and make every payload distinct.
pub fn drawing(version: cadcraft_io::Version, proxies: usize, styles: usize) -> cadcraft_engine::doc::Drawing {
    use std::fmt::Write;
    let (acadver, proxy_version) = match version {
        cadcraft_io::Version::R2000 => ("AC1015", 23),
        cadcraft_io::Version::R2007 => ("AC1021", 27),
        _ => panic!("fixture supports only the 2000 and 2007 layouts"),
    };
    let mut source = format!("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\n{acadver}\n9\n$HANDSEED\n5\n400\n0\nENDSEC\n");
    if proxies != 0 {
        write!(
            source,
            "0\nSECTION\n2\nCLASSES\n0\nCLASS\n1\nCUSTOMOBJECT\n2\nSyntheticObject\n3\nSynthetic\n90\n17\n91\n{proxies}\n280\n1\n281\n0\n0\nENDSEC\n"
        )
        .unwrap();
    }
    source.push_str(
        "0\nSECTION\n2\nENTITIES\n0\nLINE\n5\n30\n100\nAcDbEntity\n8\n0\n100\nAcDbLine\n10\n0\n20\n0\n30\n0\n11\n10\n21\n5\n31\n0\n0\nENDSEC\n\
                    0\nSECTION\n2\nOBJECTS\n0\nDICTIONARY\n5\nC\n330\n0\n100\nAcDbDictionary\n3\nACAD_VISUALSTYLE\n350\n20\n",
    );
    for i in 0..proxies {
        write!(source, "3\nProbe{i}\n350\n{:X}\n", 0x100 + i).unwrap();
    }
    source.push_str("0\nDICTIONARY\n5\n20\n330\nC\n100\nAcDbDictionary\n281\n1\n");
    for i in 0..styles {
        write!(source, "3\nSynthetic{i}\n350\n{:X}\n", 0x50 + i).unwrap();
    }
    for i in 0..styles {
        write!(
            source,
            "0\nVISUALSTYLE\n5\n{:X}\n330\n20\n100\nAcDbVisualStyle\n2\nSynthetic{i}\n70\n0\n71\n1\n72\n1\n73\n1\n90\n0\n40\n1.0\n41\n0.5\n63\n7\n\
                  74\n2\n91\n0\n64\n7\n65\n7\n75\n1\n175\n1\n42\n30.0\n92\n0\n66\n7\n43\n1.0\n76\n1\n77\n0\n78\n0\n67\n7\n79\n1\n\
                  170\n0\n171\n0\n290\n0\n174\n0\n93\n0\n44\n0.0\n173\n0\n291\n0\n",
            0x50 + i
        )
        .unwrap();
    }
    for i in 0..proxies {
        write!(
            source,
            "0\nACAD_PROXY_OBJECT\n5\n{:X}\n330\nC\n100\nAcDbProxyObject\n90\n499\n91\n500\n93\n16\n310\n{i:04X}\n340\n30\n94\n0\n95\n{proxy_version}\n70\n0\n",
            0x100 + i
        )
        .unwrap();
    }
    source.push_str("0\nENDSEC\n0\nEOF\n");
    cadcraft_io::read_dxf(source.as_bytes()).unwrap()
}
