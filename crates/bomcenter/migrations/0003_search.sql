-- 型号保留连字符等标点，兼容只输入部分料号。µ、μ 与 u 统一。
ALTER TABLE parts ADD COLUMN search_doc text GENERATED ALWAYS AS (
    translate(lower(value || ' ' || mpn || ' ' || supplier_part || ' ' || package ||
                    ' ' || manufacturer || ' ' || description), 'µμ', 'uu')
) STORED;
CREATE INDEX parts_search_trgm ON parts USING gin (search_doc public.gin_trgm_ops)
    WHERE in_library = 1;
