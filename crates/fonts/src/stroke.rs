//! "CADCraft Stroke": a single-stroke drafting font on a small grid, derived
//! from the Hershey Simplex vector font under the Hershey use notice
//! (acknowledgements below), taken from the published Hershey tables in the
//! p5-hershey-js project (data file `p5.hershey.data.js` at commit
//! 3551499e6ee5; MIT-licensed code), as recommended in the #4054 review.
//! Acknowledgements, distributed with this data per the Hershey use notice:
//! "The Hershey Fonts were originally created by Dr. A. V. Hershey while
//! working at the U. S. National Bureau of Standards." "The format of the
//! Font data in this distribution was originally created by James Hurt
//! Cognition, Inc. 900 Technology Park Drive Billerica, MA 01821
//! (mit-eddie!ci-dandelion!hurt)." Terms:
//! https://fedoraproject.org/wiki/Licensing/HersheyFontLicense — the data may
//! be converted into any format except the NTIS format; this table is such a
//! conversion into this codebase's encoding. The printable ASCII glyphs and µ
//! (the Hershey Greek mu) are the source's points exactly, moved to the glyph's
//! left edge and the baseline: (x - xmin, 9 - y). [`strokes`] scales them to a
//! cap height of 6 (the source's is 21 units), x condensed to 0.7: x / 5 and
//! y * 6 / 21. Advances are (xmax - xmin) / 5. The other characters are composed
//! here from those glyphs, scaled, flipped or overlaid (ring, bullet, ©, ®, the
//! fractions and superscripts, ¡, ¿, ¢, £, ¤, ¥, §, Ø, æ, ð, þ…), and from plain
//! segments; the diacritics are drawn over the base letter's middle, the
//! i-family's on a dotless stem so no dot sits between stem and accent.
//! No Autodesk font files, glyph data or code are included; the previous
//! measurement-derived table was removed here.
//!
//! Each glyph is `(width, strokes)`. A stroke is a run of points; each point is two characters, one
//! for x and one for y, in the source's units: x is the character's distance from `0`, y its distance
//! from `8` (the baseline; `M` is the cap height, 21, and `1` the deepest descender, -7). Strokes are
//! separated by spaces.

pub(crate) const CAP: f64 = 6.0;
pub(crate) const GAP: f64 = 1.6;

#[expect(clippy::too_many_lines, reason = "The stroke font is one static glyph table; splitting it would obscure the character-to-outline mapping.")]
pub(crate) fn glyph(c: char) -> Option<(f64, &'static str)> {
    Some(match c {
        ' ' => (3.2, ""),
        'A' => (3.6, "9M18 9MA8 4?>?"),
        'B' => (4.2, "4M48 4M=M@LAKBIBGAE@D=C 4C=C@BAAB?B<A:@9=848"),
        'C' => (4.2, "BHAJ?L=M9M7L5J4H3E3@4=5;7998=8?9A;B="),
        'D' => (4.2, "4M48 4M;M>L@JAHBEB@A=@;>9;848"),
        'E' => (3.8, "4M48 4MAM 4C<C 48A8"),
        'F' => (3.6, "4M48 4MAM 4C<C"),
        'G' => (4.2, "BHAJ?L=M9M7L5J4H3E3@4=5;7998=8?9A;B=B@ =@B@"),
        'H' => (4.4, "4M48 BMB8 4CBC"),
        'I' => (1.6, "4M48"),
        'J' => (3.2, "<M<=;::98868493:2=2?"),
        'K' => (4.2, "4M48 BM4? 9DB8"),
        'L' => (3.4, "4M48 48@8"),
        'M' => (4.8, "4M48 4M<8 DM<8 DMD8"),
        'N' => (4.4, "4M48 4MB8 BMB8"),
        'O' => (4.4, "9M7L5J4H3E3@4=5;7998=8?9A;B=C@CEBHAJ?L=M9M"),
        'P' => (4.2, "4M48 4M=M@LAKBIBFAD@C=B4B"),
        'Q' => (4.4, "9M7L5J4H3E3@4=5;7998=8?9A;B=C@CEBHAJ?L=M9M <<B6"),
        'R' => (4.2, "4M48 4M=M@LAKBIBGAE@D=C4C ;CB8"),
        'S' => (4.0, "AJ?L<M8M5L3J3H4F5E7D=B?A@@A>A;?9<888593;"),
        'T' => (3.2, "8M88 1M?M"),
        'U' => (4.4, "4M4>5;79:8<8?9A;B>BM"),
        'V' => (3.6, "1M98 AM98"),
        'W' => (4.8, "2M78 <M78 <MA8 FMA8"),
        'X' => (4.0, "3MA8 AM38"),
        'Y' => (3.6, "1M9C98 AM9C"),
        'Z' => (4.0, "AM38 3MAM 38A8"),
        '0' => (4.0, "9M6L4I3D3A4<6998;8>9@<AAAD@I>L;M9M"),
        '1' => (4.0, "6I8J;M;8"),
        '2' => (4.0, "4H4I5K6L8M<M>L?K@I@G?E=B38A8"),
        '3' => (4.0, "5M@M:E=E?D@CA@A>@;>9;888594:3<"),
        '4' => (4.0, "=M3?B? =M=8"),
        '5' => (4.0, "?M5M4D5E8F;F>E@CA@A>@;>9;888594:3<"),
        '6' => (4.0, "@J?L<M:M7L5I4D4?5;79:8;8>9@;A>A?@B>D;E:E7D5B4?"),
        '7' => (4.0, "AM78 3MAM"),
        '8' => (4.0, "8M5L4J4H5F7E;D>C@AA?A<@:?9<888594:3<3?4A6C9D=E?F@H@J?L<M8M"),
        '9' => (4.0, "@F?C=A:@9@6A4C3F3G4J6L9M:M=L?J@F@A?<=9:888594;"),
        'a' => (3.8, "?F?8 ?C=E;F8F6E4C3@3>4;6988;8=9?;"),
        'b' => (3.8, "4M48 4C6E8F;F=E?C@@@>?;=9;888694;"),
        'c' => (3.6, "?C=E;F8F6E4C3@3>4;6988;8=9?;"),
        'd' => (3.8, "?M?8 ?C=E;F8F6E4C3@3>4;6988;8=9?;"),
        'e' => (3.6, "3@?@?B>D=E;F8F6E4C3@3>4;6988;8=9?;"),
        'f' => (2.4, ":M8M6L5I58 2F9F"),
        'g' => (3.8, "?F?6>3=2;18162 ?C=E;F8F6E4C3@3>4;6988;8=9?;"),
        'h' => (3.8, "4M48 4B7E9F<F>E?B?8"),
        'i' => (1.6, "3M4L5M4N3M 4F48"),
        'j' => (2.0, "5M6L7M6N5M 6F65523111"),
        'k' => (3.4, "4M48 >F4< 8@?8"),
        'l' => (1.6, "4M48"),
        'm' => (6.0, "4F48 4B7E9F<F>E?B?8 ?BBEDFGFIEJBJ8"),
        'n' => (3.8, "4F48 4B7E9F<F>E?B?8"),
        'o' => (3.8, "8F6E4C3@3>4;6988;8=9?;@>@@?C=E;F8F"),
        'p' => (3.8, "4F41 4C6E8F;F=E?C@@@>?;=9;888694;"),
        'q' => (3.8, "?F?1 ?C=E;F8F6E4C3@3>4;6988;8=9?;"),
        'r' => (2.6, "4F48 4@5C7E9F<F"),
        's' => (3.4, ">C=E:F7F4E3C4A6@;?=>><>;=9:878493;"),
        't' => (2.4, "5M5<6988:8 2F9F"),
        'u' => (3.8, "4F4<5978:8<9?< ?F?8"),
        'v' => (3.2, "2F88 >F88"),
        'w' => (4.4, "3F78 ;F78 ;F?8 CF?8"),
        'x' => (3.4, "3F>8 >F38"),
        'y' => (3.2, "2F88 >F8864422111"),
        'z' => (3.4, ">F38 3F>F 38>8"),
        '!' => (2.0, "5M5? 5:4958695:"),
        '"' => (3.2, "4M4F <M<F"),
        '#' => (4.2, ";Q41 AQ:1 4DBD 3>A>"),
        '$' => (4.0, "8Q84 <Q<4 AJ?L<M8M5L3J3H4F5E7D=B?A@@A>A;?9<888593;"),
        '%' => (4.8, "EM38 8M:K:I9G7F5F3H3J4L6M8M:L=K@KCLEM A??>><>:@8B8D9E;E=C?A?"),
        '&' => (5.2, "GDGEFFEFDECCA>?;=9;878594:3<3>4@5A<E=F>H>J=L;M9L8J8H9E;B@;B9D8F8G9G:"),
        '\'' => (2.0, "5K4L5M6L6J5H4G"),
        '(' => (2.8, ";Q9O7L5H4C4?5:7693;1"),
        ')' => (2.8, "3Q5O7L9H:C:?9:765331"),
        '*' => (3.2, "8M8A 3J=D =J3D"),
        '+' => (5.2, "=J=8 4AFA"),
        ',' => (2.0, "6958495:69675544"),
        '-' => (5.2, "4AFA"),
        '.' => (2.0, "5:4958695:"),
        '/' => (4.4, "DQ21"),
        ':' => (2.0, "5F4E5D6E5F 5:4958695:"),
        ';' => (2.0, "5F4E5D6E5F 6958495:69675544"),
        '<' => (4.8, "DJ4AD8"),
        '=' => (5.2, "4DFD 4>F>"),
        '>' => (4.8, "4JDA48"),
        '?' => (3.6, "3H3I4K5L7M;M=L>K?I?G>E=D9B9? 9:8998:99:"),
        '@' => (5.4, "BEAG?H<H:G9F8C8@9>;=>=@>A@ <H:F9C9@:>;= BHA@A>C=E=G?HBHDGGFIDKBL?M<M9L7K5I4G3D3A4>5<7:99<8?8B9D:E; CHB@B>C="),
        '[' => (2.8, "4Q41 5Q51 4Q;Q 41;1"),
        '\\' => (2.8, "0M>5"),
        ']' => (2.8, "9Q91 :Q:1 3Q:Q 31:1"),
        '^' => (3.2, "6G8J:G 3D8I=D 8I88"),
        '_' => (3.2, "06@6"),
        '`' => (2.0, "6M5L4J4H5G6H5I"),
        '{' => (2.8, "9Q7P6O5M5K6I7H8F8D6B 7P6N6L7J8I9G9E8C4A8?9=9;8978666472 6@8>8<7:695755637291"),
        '|' => (1.6, "4Q41"),
        '}' => (2.8, "5Q7P8O9M9K8I7H6F6D8B 7P8N8L7J6I5G5E6C:A6?5=5;6978868472 8@6>6<7:899795837251"),
        '~' => (4.8, "3>3@4C6D8D:C>@@?B?D@EB 3@4B6C8C:B>?@>B>D?EBED"),
        '°' => (1.71, "3M2M1L0J0I1H2G3F4F5G6H7I7J6L5M4M3M"),
        '•' => (1.71, "3C2C1B0@0?1>2=3<4<5=6>7?7@6B5C4C3C"),
        '±' => (3.9, ":L:> 3EAE 3:A:"),
        'Ø' => (4.4, "9M7L5J4H3E3@4=5;7998=8?9A;B=C@CEBHAJ?L=M9M CM38"),
        'ø' => (3.8, "8F6E4C3@3>4;6988;8=9?;@>@@?C=E;F8F @F38"),
        '⌀' => (4.4, "9M7L5J4H3E3@4=5;7998=8?9A;B=C@CEBHAJ?L=M9M CM38"),
        '∅' => (4.4, "9M7L5J4H3E3@4=5;7998=8?9A;B=C@CEBHAJ?L=M9M CM38"),
        '\u{00A1}' => (2.0, "585F 5K4L5M6L5K"),
        '\u{00A2}' => (3.6, "?C=E;F8F6E4C3@3>4;6988;8=9?; 9I95"),
        '\u{00A3}' => (4.0, "9M7L6K5I5G6E7D9C;C=D>E?G?I>K=L;M9M 5H58 38@8 2A<A"),
        '\u{00A4}' => (3.8, "8F7E5D4A4@5=7<8;;;<<>=?@?A>D<E;F8F 6D3G =D@G 6=3: ==@:"),
        '\u{00A5}' => (3.6, "1M9C98 AM9C 3A?A 3=?="),
        '\u{00A6}' => (1.6, "4M4C 4=43"),
        '\u{00A7}' => (3.2, "5M4L3J2G2F3C4A5@8@9A:C;F;G:J9L8M5M 8E7D6B5?5>6;7988;8<9=;>>>?=B<D;E8E"),
        '\u{00A8}' => (2.32, "3M2L3K4L3M 9M8L9K:L9M"),
        '\u{00A9}' => (4.14, "8M6L3J2H1F1A2?3=6;8:=:?;B=C?DADFCHBJ?L=M8M ?F>G=H<H:H8H7G7F6E6B7A7@8?:?<?=?>@?A"),
        '\u{00AA}' => (3.0, "<M<C <K;L9M7M5L4K3I3G4E5D7C9C;D<E"),
        '\u{00AB}' => (5.84, "=H4A=: HH?AH:"),
        '\u{00AC}' => (5.6, "4AFAF;"),
        '\u{00AE}' => (4.14, "8M6L3J2H1F1A2?3=6;8:=:?;B=C?DADFCHBJ?L=M8M 7H7? 7H<H>H>G?F?E>E>D<D7D ;D??"),
        '\u{00AF}' => (5.2, "4MFM"),
        '\u{00B2}' => (3.0, "4K4L5M6M9M:M;L;K;J;I9H3C<C"),
        '\u{00B3}' => (3.0, "4M;M8I9I;I;H<G<F;D:C8C6C4C4D3E"),
        '\u{00B9}' => (2.4, "4K5L7M7C"),
        '\u{00B4}' => (2.0, "7M3I"),
        '\u{00B5}' => (4.2, "7F11 6B5=5:7898;9=;?? AF??>;>9?8A8C:D<"),
        '\u{00B6}' => (3.96, "@M@4 ;M;4 @M8M5L4K3I3F4D5C8B;B"),
        '\u{00B7}' => (1.6, "4B3A4@5A4B"),
        '\u{00B8}' => (1.4, "38463413"),
        '\u{00BA}' => (3.0, "6M5L4K3I3G4E5D6C9C:D;E<G<I;K:L9M6M"),
        '\u{00BB}' => (5.84, "5H>A5: @HIA@:"),
        '\u{00BC}' => (5.2, "2K3L5M5C CM68 EB?;H; EBE8"),
        '\u{00BD}' => (5.2, "2K3L5M5C CM68 A@AABBCBEBFBGAG@G?G>F=@8H8"),
        '\u{00BE}' => (5.2, "2M8M5I6I7I8H8G8F8D7C5C4C2C2D1E DM78 EB?;H; EBE8"),
        '\u{00BF}' => (3.6, "?=?<>:=9;878594:3<3>4@5A9C9F 9K:L9M8L9K"),
        '\u{00C6}' => (5.21, ":M18 =M=8 :MIM =CEC =8I8 4?=?"),
        '\u{00D0}' => (4.2, "4M48 4M;M>L@JAHBEB@A=@;>9;848 0C9C"),
        '\u{00D7}' => (3.0, "3D=: =D3:"),
        '\u{00DE}' => (4.2, "4M48 4K=K@JAJBHBFAD@D=C4C"),
        '\u{00DF}' => (3.15, "484H5K7M9M;L<J<G;E8D;C=A=<<::878"),
        '\u{00E6}' => (5.15, "=F=8 =C;E9F7F5E3C2@2>3;597898;9=; =@G@GBFDEEDFAF@E>C=@=>>;@9A8D8E9G;"),
        '\u{00F0}' => (5.0, "8F6E4C3@3>4;6988;8=9?;@>@@?C=E;F8F 5M9K=G?C 6H=L"),
        '\u{00F7}' => (5.2, "4AFA =H<G=F>G=H =<<;=:>;=<"),
        '\u{00FE}' => (4.2, "4M41 4C6E8F;F=E?C@@@>?;=9;888694;"),
        '\u{00C0}' => (3.6, "9M18 9MA8 4?>? 6U;P"),
        '\u{00C1}' => (3.6, "9M18 9MA8 4?>? <U7P"),
        '\u{00C2}' => (3.6, "9M18 9MA8 4?>? 5P9U=P"),
        '\u{00C3}' => (3.6, "9M18 9MA8 4?>? 3P4S6T8S:Q<P>Q?T"),
        '\u{00C4}' => (3.6, "9M18 9MA8 4?>? 5S4R5Q6R5S =S<R=Q>R=S"),
        '\u{00C5}' => (3.6, "9M18 9MA8 4?>? 8V7V6U6S6Q7P8P:P;P<Q<S<U;V:V8V"),
        '\u{00C7}' => (4.2, "BHAJ?L=M9M7L5J4H3E3@4=5;7998=8?9A;B= ;8<6;493"),
        '\u{00C8}' => (3.8, "4M48 4MAM 4C<C 48A8 8U=P"),
        '\u{00C9}' => (3.8, "4M48 4MAM 4C<C 48A8 >U9P"),
        '\u{00CA}' => (3.8, "4M48 4MAM 4C<C 48A8 7P;U?P"),
        '\u{00CB}' => (3.8, "4M48 4MAM 4C<C 48A8 7S6R7Q8R7S ?S>R?Q@R?S"),
        '\u{00CC}' => (1.6, "4M48 1U6P"),
        '\u{00CD}' => (1.6, "4M48 7U2P"),
        '\u{00CE}' => (1.6, "4M48 0P4U8P"),
        '\u{00CF}' => (1.6, "4M48 1S0R1Q2R1S 7S6R7Q8R7S"),
        '\u{00D1}' => (4.4, "4M48 4MB8 BMB8 5P6S8T:S<Q>P@QAT"),
        '\u{00D2}' => (4.4, "9M7L5J4H3E3@4=5;7998=8?9A;B=C@CEBHAJ?L=M9M 8U=P"),
        '\u{00D3}' => (4.4, "9M7L5J4H3E3@4=5;7998=8?9A;B=C@CEBHAJ?L=M9M >U9P"),
        '\u{00D4}' => (4.4, "9M7L5J4H3E3@4=5;7998=8?9A;B=C@CEBHAJ?L=M9M 7P;U?P"),
        '\u{00D5}' => (4.4, "9M7L5J4H3E3@4=5;7998=8?9A;B=C@CEBHAJ?L=M9M 5P6S8T:S<Q>P@QAT"),
        '\u{00D6}' => (4.4, "9M7L5J4H3E3@4=5;7998=8?9A;B=C@CEBHAJ?L=M9M 7S6R7Q8R7S ?S>R?Q@R?S"),
        '\u{00D9}' => (4.4, "4M4>5;79:8<8?9A;B>BM 8U=P"),
        '\u{00DA}' => (4.4, "4M4>5;79:8<8?9A;B>BM >U9P"),
        '\u{00DB}' => (4.4, "4M4>5;79:8<8?9A;B>BM 7P;U?P"),
        '\u{00DC}' => (4.4, "4M4>5;79:8<8?9A;B>BM 7S6R7Q8R7S ?S>R?Q@R?S"),
        '\u{00DD}' => (3.6, "1M9C98 AM9C <U7P"),
        '\u{00E0}' => (3.8, "?F?8 ?C=E;F8F6E4C3@3>4;6988;8=9?; 6N;I"),
        '\u{00E1}' => (3.8, "?F?8 ?C=E;F8F6E4C3@3>4;6988;8=9?; <N7I"),
        '\u{00E2}' => (3.8, "?F?8 ?C=E;F8F6E4C3@3>4;6988;8=9?; 5I9N=I"),
        '\u{00E3}' => (3.8, "?F?8 ?C=E;F8F6E4C3@3>4;6988;8=9?; 3I4L6M8L:J<I>J?M"),
        '\u{00E4}' => (3.8, "?F?8 ?C=E;F8F6E4C3@3>4;6988;8=9?; 5L4K5J6K5L =L<K=J>K=L"),
        '\u{00E5}' => (3.8, "?F?8 ?C=E;F8F6E4C3@3>4;6988;8=9?; 8O7O6N6L6J7I8I:I;I<J<L<N;O:O8O"),
        '\u{00E7}' => (3.6, "?C=E;F8F6E4C3@3>4;6988;8=9?; 98:69473"),
        '\u{00E8}' => (3.6, "3@?@?B>D=E;F8F6E4C3@3>4;6988;8=9?; 6N;I"),
        '\u{00E9}' => (3.6, "3@?@?B>D=E;F8F6E4C3@3>4;6988;8=9?; <N7I"),
        '\u{00EA}' => (3.6, "3@?@?B>D=E;F8F6E4C3@3>4;6988;8=9?; 5I9N=I"),
        '\u{00EB}' => (3.6, "3@?@?B>D=E;F8F6E4C3@3>4;6988;8=9?; 5L4K5J6K5L =L<K=J>K=L"),
        '\u{00EC}' => (1.6, "4F48 1N6I"),
        '\u{00ED}' => (1.6, "4F48 7N2I"),
        '\u{00EE}' => (1.6, "4F48 0I4N8I"),
        '\u{00EF}' => (1.6, "4F48 1L0K1J2K1L 7L6K7J8K7L"),
        '\u{00F1}' => (3.8, "4F48 4B7E9F<F>E?B?8 4I5L7M9L;J=I?J@M"),
        '\u{00F2}' => (3.8, "8F6E4C3@3>4;6988;8=9?;@>@@?C=E;F8F 7N<I"),
        '\u{00F3}' => (3.8, "8F6E4C3@3>4;6988;8=9?;@>@@?C=E;F8F =N8I"),
        '\u{00F4}' => (3.8, "8F6E4C3@3>4;6988;8=9?;@>@@?C=E;F8F 6I:N>I"),
        '\u{00F5}' => (3.8, "8F6E4C3@3>4;6988;8=9?;@>@@?C=E;F8F 4I5L7M9L;J=I?J@M"),
        '\u{00F6}' => (3.8, "8F6E4C3@3>4;6988;8=9?;@>@@?C=E;F8F 6L5K6J7K6L >L=K>J?K>L"),
        '\u{00F9}' => (3.8, "4F4<5978:8<9?< ?F?8 7N<I"),
        '\u{00FA}' => (3.8, "4F4<5978:8<9?< ?F?8 =N8I"),
        '\u{00FB}' => (3.8, "4F4<5978:8<9?< ?F?8 6I:N>I"),
        '\u{00FC}' => (3.8, "4F4<5978:8<9?< ?F?8 6L5K6J7K6L >L=K>J?K>L"),
        '\u{00FD}' => (3.2, "2F88 >F8864422111 ;N6I"),
        '\u{00FF}' => (3.2, "2F88 >F8864422111 4L3K4J5K4L <L;K<J=K<L"),
        '\u{0178}' => (3.6, "1M9C98 AM9C 5S4R5Q6R5S =S<R=Q>R=S"),
        _ => return None,
    })
}

/// Decode one stroke string into point lists in font units.
pub(crate) fn strokes(spec: &str) -> Vec<Vec<(f64, f64)>> {
    spec.split(' ')
        .filter(|s| !s.is_empty())
        .map(|s| {
            let b = s.as_bytes();
            b.chunks(2)
                .filter_map(|p| {
                    let x = f64::from(p.first()?.checked_sub(b'0')?) / 5.0;
                    let y = (f64::from(*p.get(1)?) - f64::from(b'8')) * CAP / 21.0;
                    Some((x, y))
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_sign_has_two_loops_and_reaches_cap_height() {
        let (_, spec) = glyph('§').unwrap();
        let paths = strokes(spec);
        let loops = paths.iter().filter(|path| path.len() >= 4 && path.first() == path.last()).count();
        assert_eq!(loops, 2, "a section sign must not look like a lowercase s");
        let top = paths.iter().flatten().map(|&(_, y)| y).fold(f64::NEG_INFINITY, f64::max);
        assert!((top - CAP).abs() < f64::EPSILON);
    }

    #[test]
    fn capital_thorn_keeps_its_bowl_in_the_upper_half_of_the_stem() {
        let (_, spec) = glyph('Þ').unwrap();
        let paths = strokes(spec);
        let [stem, bowl] = paths.as_slice() else { panic!("expected a stem and a bowl") };
        let bottom = stem.iter().map(|&(_, y)| y).fold(f64::INFINITY, f64::min);
        let top = stem.iter().map(|&(_, y)| y).fold(f64::NEG_INFINITY, f64::max);
        let middle = f64::midpoint(bottom, top);
        assert!(bowl.iter().all(|&(_, y)| y >= middle && y < top));
    }

    #[test]
    fn pound_sign_has_a_closed_upper_loop() {
        let (_, spec) = glyph('£').unwrap();
        let paths = strokes(spec);
        assert!(paths.iter().any(|path| path.len() >= 4 && path.first() == path.last() && path.iter().all(|&(_, y)| y >= CAP / 2.0)));
    }

    #[test]
    fn inverted_question_mark_rotates_the_regular_mark_in_the_cap_box() {
        let (width, normal) = glyph('?').unwrap();
        let (_, inverted) = glyph('¿').unwrap();
        let (normal, inverted) = (strokes(normal), strokes(inverted));
        assert_eq!(inverted.len(), normal.len());
        for (path, turned) in normal.iter().zip(&inverted) {
            assert_eq!(path.len(), turned.len());
            for (&(x, y), &(tx, ty)) in path.iter().zip(turned) {
                assert!((width - x - tx).abs() < 1e-9 && (CAP - y - ty).abs() < 1e-9, "({x}, {y}) turned to ({tx}, {ty})");
            }
        }
    }

    #[test]
    fn division_dots_have_equal_clearance_from_the_bar() {
        let (_, spec) = glyph('÷').unwrap();
        let paths = strokes(spec);
        let [bar, upper, lower] = paths.as_slice() else { panic!("expected a bar and two dots") };
        let y = bar[0].1;
        let upper_bottom = upper.iter().map(|&(_, y)| y).fold(f64::INFINITY, f64::min);
        let lower_top = lower.iter().map(|&(_, y)| y).fold(f64::NEG_INFINITY, f64::max);
        assert!(upper_bottom > y && lower_top < y);
        assert!(((upper_bottom - y) - (y - lower_top)).abs() < 1e-9);
    }

    /// The i-family accents sit on the dotless stem: the accented letters have the stem of the plain `i`
    /// and none of its dot.
    #[test]
    fn accented_i_letters_have_no_dot_stroke() {
        let plain = strokes(glyph('i').unwrap().1);
        let [dot, stem] = plain.as_slice() else { panic!("expected a dot and a stem") };
        for c in ['ì', 'í', 'î', 'ï'] {
            let paths = strokes(glyph(c).unwrap().1);
            assert!(paths.contains(stem) && !paths.contains(dot), "{c}: {paths:?}");
        }
    }

    /// Round letters are drawn round: no corner of theirs is a right angle or sharper, as the steps of a
    /// table rounded to a coarse grid are (#4703).
    #[test]
    fn round_letters_have_no_steps() {
        for c in "CGOQS0689acdeos".chars() {
            for path in strokes(glyph(c).unwrap().1) {
                // A straight stroke has no corners; `e` turns sharply where its bar meets the bowl.
                let from = usize::from(c == 'e');
                for w in path.get(from..).unwrap_or_default().windows(3) {
                    let [a, b, d] = [w[0], w[1], w[2]];
                    let dot = (b.0 - a.0) * (d.0 - b.0) + (b.1 - a.1) * (d.1 - b.1);
                    assert!(dot > 1e-9, "{c:?} turns a square corner at {b:?}");
                }
            }
        }
    }

    /// Every diaeresis letter draws two separated dots: a repeated stroke at
    /// one x position draws only one dot, so the umlaut must not collapse.
    #[test]
    fn diaeresis_letters_have_two_distinct_dot_strokes() {
        let dots_of = |spec: &str| -> Vec<f64> {
            strokes(spec)
                .into_iter()
                .filter(|path| path.first() == path.last() && path.iter().all(|p| (p.0 - path[0].0).abs() < 0.5 && (p.1 - path[0].1).abs() < 1.0))
                .map(|path| path[0].0)
                .collect()
        };
        for c in "äëïöüÿÄËÏÖÜŸ".chars() {
            let (_, spec) = glyph(c).unwrap();
            let xs = dots_of(spec);
            assert_eq!(xs.len(), 2, "{c} has two dot strokes: {spec}");
            assert_ne!(xs[0], xs[1], "{c}'s dots sit at separate x positions: {spec}");
        }
    }
}
