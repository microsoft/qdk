@0 = internal constant [4 x i8] c"0_t\00"
@1 = internal constant [6 x i8] c"1_t0a\00"
@2 = internal constant [8 x i8] c"2_t0a0r\00"
@3 = internal constant [8 x i8] c"3_t0a1r\00"
@4 = internal constant [8 x i8] c"4_t0a2r\00"
@5 = internal constant [8 x i8] c"5_t0a3r\00"
@6 = internal constant [6 x i8] c"6_t1a\00"
@7 = internal constant [8 x i8] c"7_t1a0r\00"
@8 = internal constant [8 x i8] c"8_t1a1r\00"
@9 = internal constant [8 x i8] c"9_t1a2r\00"
@10 = internal constant [9 x i8] c"10_t1a3r\00"
@array0 = internal constant [4 x ptr] [ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 3 to ptr)]

define i64 @ENTRYPOINT__main() #0 {
block_0:
  %var_4 = alloca i64
  %var_14 = alloca i64
  %var_23 = alloca i64
  %var_32 = alloca i64
  %var_38 = alloca i64
  %var_46 = alloca i64
  call void @__quantum__rt__initialize(ptr null)
  call void @X(ptr inttoptr (i64 4 to ptr))
  call void @H(ptr inttoptr (i64 4 to ptr))
  store i64 0, ptr %var_4
  br label %block_1
block_1:
  %var_5 = load i64, ptr %var_4
  %var_6 = icmp slt i64 %var_5, 4
  br i1 %var_6, label %block_2, label %block_3
block_2:
  %var_73 = load i64, ptr %var_4
  %var_74_offset_chk = icmp slt i64 %var_73, 0
  %var_74_offset = select i1 %var_74_offset_chk, i64 1, i64 0
  %var_74 = getelementptr [4 x ptr], ptr @array0, i64 %var_74_offset, i64 %var_73
  %var_7 = load ptr, ptr %var_74
  call void @H(ptr %var_7)
  %var_9 = add i64 %var_73, 1
  store i64 %var_9, ptr %var_4
  br label %block_1
block_3:
  call void @CX(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 4 to ptr))
  store i64 3, ptr %var_14
  br label %block_4
block_4:
  %var_15 = load i64, ptr %var_14
  %var_16 = icmp sge i64 %var_15, 0
  br i1 %var_16, label %block_5, label %block_6
block_5:
  %var_17 = load i64, ptr %var_14
  %var_70_offset_chk = icmp slt i64 %var_17, 0
  %var_70_offset = select i1 %var_70_offset_chk, i64 1, i64 0
  %var_70 = getelementptr [4 x ptr], ptr @array0, i64 %var_70_offset, i64 %var_17
  %var_18 = load ptr, ptr %var_70
  call void @H__Adj(ptr %var_18)
  %var_71 = load i64, ptr %var_14
  %var_21 = add i64 %var_71, -1
  store i64 %var_21, ptr %var_14
  br label %block_4
block_6:
  call void @__quantum__qis__m__body(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 0 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 2 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 3 to ptr))
  store i64 0, ptr %var_23
  br label %block_7
block_7:
  %var_24 = load i64, ptr %var_23
  %var_25 = icmp slt i64 %var_24, 4
  br i1 %var_25, label %block_8, label %block_9
block_8:
  %var_67 = load i64, ptr %var_23
  %var_68_offset_chk = icmp slt i64 %var_67, 0
  %var_68_offset = select i1 %var_68_offset_chk, i64 1, i64 0
  %var_68 = getelementptr [4 x ptr], ptr @array0, i64 %var_68_offset, i64 %var_67
  %var_26 = load ptr, ptr %var_68
  call void @Reset(ptr %var_26)
  %var_29 = add i64 %var_67, 1
  store i64 %var_29, ptr %var_23
  br label %block_7
block_9:
  call void @Reset(ptr inttoptr (i64 4 to ptr))
  call void @X(ptr inttoptr (i64 4 to ptr))
  call void @H(ptr inttoptr (i64 4 to ptr))
  store i64 0, ptr %var_32
  br label %block_10
block_10:
  %var_33 = load i64, ptr %var_32
  %var_34 = icmp slt i64 %var_33, 4
  br i1 %var_34, label %block_11, label %block_12
block_11:
  %var_64 = load i64, ptr %var_32
  %var_65_offset_chk = icmp slt i64 %var_64, 0
  %var_65_offset = select i1 %var_65_offset_chk, i64 1, i64 0
  %var_65 = getelementptr [4 x ptr], ptr @array0, i64 %var_65_offset, i64 %var_64
  %var_35 = load ptr, ptr %var_65
  call void @H(ptr %var_35)
  %var_37 = add i64 %var_64, 1
  store i64 %var_37, ptr %var_32
  br label %block_10
block_12:
  call void @X(ptr inttoptr (i64 4 to ptr))
  store i64 3, ptr %var_38
  br label %block_13
block_13:
  %var_39 = load i64, ptr %var_38
  %var_40 = icmp sge i64 %var_39, 0
  br i1 %var_40, label %block_14, label %block_15
block_14:
  %var_41 = load i64, ptr %var_38
  %var_61_offset_chk = icmp slt i64 %var_41, 0
  %var_61_offset = select i1 %var_61_offset_chk, i64 1, i64 0
  %var_61 = getelementptr [4 x ptr], ptr @array0, i64 %var_61_offset, i64 %var_41
  %var_42 = load ptr, ptr %var_61
  call void @H__Adj(ptr %var_42)
  %var_62 = load i64, ptr %var_38
  %var_44 = add i64 %var_62, -1
  store i64 %var_44, ptr %var_38
  br label %block_13
block_15:
  call void @__quantum__qis__m__body(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 4 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 5 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 6 to ptr))
  call void @__quantum__qis__m__body(ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 7 to ptr))
  store i64 0, ptr %var_46
  br label %block_16
block_16:
  %var_47 = load i64, ptr %var_46
  %var_48 = icmp slt i64 %var_47, 4
  br i1 %var_48, label %block_17, label %block_18
block_17:
  %var_58 = load i64, ptr %var_46
  %var_59_offset_chk = icmp slt i64 %var_58, 0
  %var_59_offset = select i1 %var_59_offset_chk, i64 1, i64 0
  %var_59 = getelementptr [4 x ptr], ptr @array0, i64 %var_59_offset, i64 %var_58
  %var_49 = load ptr, ptr %var_59
  call void @Reset(ptr %var_49)
  %var_51 = add i64 %var_58, 1
  store i64 %var_51, ptr %var_46
  br label %block_16
block_18:
  call void @Reset(ptr inttoptr (i64 4 to ptr))
  call void @__quantum__rt__tuple_record_output(i64 2, ptr @0)
  call void @__quantum__rt__array_record_output(i64 4, ptr @1)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 0 to ptr), ptr @2)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 1 to ptr), ptr @3)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 2 to ptr), ptr @4)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 3 to ptr), ptr @5)
  call void @__quantum__rt__array_record_output(i64 4, ptr @6)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 4 to ptr), ptr @7)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 5 to ptr), ptr @8)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 6 to ptr), ptr @9)
  call void @__quantum__rt__result_record_output(ptr inttoptr (i64 7 to ptr), ptr @10)
  ret i64 0
}

declare void @__quantum__rt__initialize(ptr)

define internal void @X(ptr %var_2) {
block_19:
  call void @__quantum__qis__x__body(ptr %var_2)
  ret void
}

declare void @__quantum__qis__x__body(ptr)

define internal void @H(ptr %var_3) {
block_20:
  call void @__quantum__qis__h__body(ptr %var_3)
  ret void
}

declare void @__quantum__qis__h__body(ptr)

define internal void @CX(ptr %var_10, ptr %var_11) {
block_21:
  call void @__quantum__qis__cx__body(ptr %var_10, ptr %var_11)
  ret void
}

declare void @__quantum__qis__cx__body(ptr, ptr)

define internal void @H__Adj(ptr %var_20) {
block_22:
  call void @__quantum__qis__h__body(ptr %var_20)
  ret void
}

declare void @__quantum__qis__m__body(ptr, ptr) #1

define internal void @Reset(ptr %var_28) {
block_23:
  call void @__quantum__qis__reset__body(ptr %var_28)
  ret void
}

declare void @__quantum__qis__reset__body(ptr) #1

declare void @__quantum__rt__tuple_record_output(i64, ptr)

declare void @__quantum__rt__array_record_output(i64, ptr)

declare void @__quantum__rt__result_record_output(ptr, ptr)

attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="5" "required_num_results"="8" }
attributes #1 = { "irreversible" }
attributes #2 = { nofree nosync nounwind willreturn memory(argmem: read) }

; module flags

!llvm.module.flags = !{!0, !1, !2, !3, !4, !5, !6, !7, !8, !9}

!0 = !{i32 1, !"qir_major_version", i32 2}
!1 = !{i32 7, !"qir_minor_version", i32 1}
!2 = !{i32 1, !"dynamic_qubit_management", i1 false}
!3 = !{i32 1, !"dynamic_result_management", i1 false}
!4 = !{i32 5, !"int_computations", !{!"i64"}}
!5 = !{i32 5, !"float_computations", !{!"double"}}
!6 = !{i32 7, !"backwards_branching", i2 3}
!7 = !{i32 1, !"arrays", i1 true}
!8 = !{i32 1, !"ir_functions", i1 true}
!9 = !{i32 1, !"writable_results", i1 true}
