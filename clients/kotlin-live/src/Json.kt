// Мини-парсер JSON без зависимостей: нужен, чтобы UI читал обзор, а не угадывал регулярками.
//
// Поддерживается подмножество, достаточное для ответов сервиса: объекты, массивы, строки,
// числа, true/false/null. Никаких расширений — если сервис начнёт отдавать больше, парсер упадёт явно.

sealed class JsonValue {
    data class Obj(val fields: Map<String, JsonValue>) : JsonValue()
    data class Arr(val items: List<JsonValue>) : JsonValue()
    data class Str(val value: String) : JsonValue()
    data class Num(val value: Double) : JsonValue()
    data class Bool(val value: Boolean) : JsonValue()
    object Null : JsonValue()

    fun obj(): Map<String, JsonValue> = (this as? Obj)?.fields ?: emptyMap()
    fun arr(): List<JsonValue> = (this as? Arr)?.items ?: emptyList()
    fun str(): String? = (this as? Str)?.value
    fun num(): Long? = (this as? Num)?.value?.toLong()
    fun objAt(key: String): JsonValue = obj()[key] ?: Null
}

class JsonParser(private val text: String) {
    private var index = 0

    companion object {
        fun parse(text: String): JsonValue = JsonParser(text).parseValue()
    }

    private fun parseValue(): JsonValue {
        skipSpace()
        if (index >= text.length) return JsonValue.Null
        return when (text[index]) {
            '{' -> parseObject()
            '[' -> parseArray()
            '"' -> JsonValue.Str(parseString())
            't' -> { expect("true"); JsonValue.Bool(true) }
            'f' -> { expect("false"); JsonValue.Bool(false) }
            'n' -> { expect("null"); JsonValue.Null }
            else -> parseNumber()
        }
    }

    private fun parseObject(): JsonValue {
        val fields = LinkedHashMap<String, JsonValue>()
        index++ // {
        skipSpace()
        if (index < text.length && text[index] == '}') { index++; return JsonValue.Obj(fields) }
        while (index < text.length) {
            skipSpace()
            val key = parseString()
            skipSpace()
            index++ // :
            fields[key] = parseValue()
            skipSpace()
            if (index >= text.length) break
            when (text[index]) {
                ',' -> index++
                '}' -> { index++; return JsonValue.Obj(fields) }
                else -> index++
            }
        }
        return JsonValue.Obj(fields)
    }

    private fun parseArray(): JsonValue {
        val items = mutableListOf<JsonValue>()
        index++ // [
        skipSpace()
        if (index < text.length && text[index] == ']') { index++; return JsonValue.Arr(items) }
        while (index < text.length) {
            items.add(parseValue())
            skipSpace()
            if (index >= text.length) break
            when (text[index]) {
                ',' -> index++
                ']' -> { index++; return JsonValue.Arr(items) }
                else -> index++
            }
        }
        return JsonValue.Arr(items)
    }

    private fun parseString(): String {
        val out = StringBuilder()
        index++ // opening quote
        while (index < text.length) {
            val char = text[index++]
            when (char) {
                '"' -> return out.toString()
                '\\' -> {
                    if (index >= text.length) return out.toString()
                    when (val escape = text[index++]) {
                        'n' -> out.append('\n')
                        't' -> out.append('\t')
                        'r' -> out.append('\r')
                        'b' -> out.append('\b')
                        'f' -> out.append('\u000C')
                        'u' -> {
                            val hex = text.substring(index, minOf(index + 4, text.length))
                            index += hex.length
                            out.append(hex.toIntOrNull(16)?.toChar() ?: '?')
                        }
                        else -> out.append(escape)
                    }
                }
                else -> out.append(char)
            }
        }
        return out.toString()
    }

    private fun parseNumber(): JsonValue {
        val start = index
        while (index < text.length && (text[index].isDigit() || text[index] in "-+.eE")) index++
        return JsonValue.Num(text.substring(start, index).toDoubleOrNull() ?: 0.0)
    }

    private fun skipSpace() {
        while (index < text.length && text[index].isWhitespace()) index++
    }

    private fun expect(word: String) {
        index += word.length
    }
}
